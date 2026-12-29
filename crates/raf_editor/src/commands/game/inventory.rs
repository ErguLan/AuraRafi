//! Scene inventory commands shared by console, Agent, CLI and MCP.
//!
//! Mutations write `SceneNode.item` / `SceneNode.container` through the game
//! command context so undo, revision and attached clients stay on the same
//! kernel as every other scene edit.

use raf_core::scene::inventory::{Container, ItemDefinition, ItemInstance, Slot};
use serde_json::json;

use super::query::{resolve_target, resolve_text_target};
use super::*;

const INVENTORY_COMMANDS: &[&str] = &[
    "inventory.inspect",
    "inventory.item.attach",
    "inventory.item.remove",
    "inventory.container.attach",
    "inventory.container.remove",
    "inventory.add",
    "inventory.remove",
    "inventory.transfer",
];

pub(super) fn is_inventory_command(name: &str) -> bool {
    INVENTORY_COMMANDS.contains(&name)
}

fn required_target(
    command: &ParsedCommand,
    ctx: &GameCommandContext<'_>,
) -> Result<SceneNodeId, String> {
    resolve_target(command, ctx.scene, ctx.selection)
        .ok_or_else(|| "inventory command requires a live target entity.".to_string())
}

fn definition_from_command(command: &ParsedCommand, fallback_id: &str) -> ItemDefinition {
    let id = command
        .arg("definition")
        .or_else(|| command.arg("item"))
        .unwrap_or(fallback_id)
        .trim()
        .to_string();
    let mut definition = ItemDefinition::new(id);
    if let Some(stack) = command.arg("max_stack").and_then(|raw| raw.parse().ok()) {
        definition.max_stack = stack;
    } else {
        definition.max_stack = 99;
    }
    definition
}

fn count_arg(command: &ParsedCommand, default: u32) -> Result<u32, String> {
    match command.arg("count") {
        None => Ok(default),
        Some(raw) => raw
            .parse::<u32>()
            .map_err(|_| format!("count must be an unsigned integer; got '{raw}'")),
    }
}

fn inspect(command: &ParsedCommand, ctx: &GameCommandContext<'_>) -> Result<CommandOutput, String> {
    let id = required_target(command, ctx)?;
    let node = ctx
        .scene
        .get(id)
        .ok_or_else(|| "inventory target disappeared.".to_string())?;
    Ok(CommandOutput::info(
        format!("Inventory {}", node.name),
        vec![format!(
            "item={} container_slots={}",
            node.item
                .as_ref()
                .map(|item| item.definition.as_str())
                .unwrap_or("none"),
            node.container
                .as_ref()
                .map(|container| container.slots.len())
                .unwrap_or(0)
        )],
        json!({
            "ok": true,
            "target": node.name,
            "item": node.item,
            "container": node.container,
        }),
    ))
}

fn attach_item(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let id = required_target(command, ctx)?;
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "inventory target disappeared.".to_string())?;
    if node.item.is_some() {
        return Err("target already has an item instance.".to_string());
    }
    let definition = definition_from_command(command, &node.uuid.to_string());
    definition
        .validate()
        .map_err(|error| format!("invalid item definition: {error}"))?;
    let count = count_arg(command, 1)?;
    node.item = Some(ItemInstance::with_definition(definition, count));
    Ok(CommandOutput::changed(
        format!("Item attached to {}", node.name),
        vec![format!("count: {count}")],
        json!({"ok": true, "target": node.name, "item": node.item}),
    ))
}

fn remove_item(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let id = required_target(command, ctx)?;
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "inventory target disappeared.".to_string())?;
    node.item = None;
    Ok(CommandOutput::changed(
        format!("Item removed from {}", node.name),
        Vec::new(),
        json!({"ok": true, "target": node.name}),
    ))
}

fn attach_container(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let id = required_target(command, ctx)?;
    let slots = command
        .arg("slots")
        .and_then(|raw| raw.parse::<usize>().ok())
        .unwrap_or(8)
        .clamp(1, 64);
    let capacity = command
        .arg("capacity")
        .and_then(|raw| raw.parse::<u32>().ok())
        .unwrap_or(99)
        .max(1);
    let kind = command.arg("kind").unwrap_or("any").to_string();
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "inventory target disappeared.".to_string())?;
    if node.container.is_some() {
        return Err("target already has a container.".to_string());
    }
    node.container = Some(Container::new(
        (0..slots)
            .map(|_| Slot::new(kind.clone(), capacity))
            .collect(),
        true,
    ));
    Ok(CommandOutput::changed(
        format!("Container attached to {}", node.name),
        vec![format!("slots: {slots}"), format!("capacity: {capacity}")],
        json!({"ok": true, "target": node.name, "container": node.container}),
    ))
}

fn remove_container(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let id = required_target(command, ctx)?;
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "inventory target disappeared.".to_string())?;
    node.container = None;
    Ok(CommandOutput::changed(
        format!("Container removed from {}", node.name),
        Vec::new(),
        json!({"ok": true, "target": node.name}),
    ))
}

fn add_units(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let id = required_target(command, ctx)?;
    let definition = definition_from_command(command, "item");
    definition
        .validate()
        .map_err(|error| format!("invalid item definition: {error}"))?;
    let count = count_arg(command, 1)?;
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "inventory target disappeared.".to_string())?;
    let container = node
        .container
        .as_mut()
        .ok_or_else(|| "target has no container.".to_string())?;
    let remainder = container.add(&definition, count, 1.0);
    if remainder == count {
        return Err("container rejected the requested units.".to_string());
    }
    Ok(CommandOutput::changed(
        format!("Added {} to {}", count - remainder, node.name),
        vec![format!("remainder: {remainder}")],
        json!({
            "ok": true,
            "target": node.name,
            "added": count - remainder,
            "remainder": remainder,
            "container": node.container,
        }),
    ))
}

fn remove_units(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let id = required_target(command, ctx)?;
    let definition = command
        .arg("definition")
        .or_else(|| command.arg("item"))
        .ok_or_else(|| "definition is required.".to_string())?
        .to_string();
    let count = count_arg(command, 1)?;
    let node = ctx
        .scene
        .get_mut(id)
        .ok_or_else(|| "inventory target disappeared.".to_string())?;
    let container = node
        .container
        .as_mut()
        .ok_or_else(|| "target has no container.".to_string())?;
    if !container.remove(&definition, count) {
        return Err("container does not hold the requested units.".to_string());
    }
    Ok(CommandOutput::changed(
        format!("Removed {count} {definition} from {}", node.name),
        Vec::new(),
        json!({"ok": true, "target": node.name, "container": node.container}),
    ))
}

fn transfer_units(
    command: &ParsedCommand,
    ctx: &mut GameCommandContext<'_>,
) -> Result<CommandOutput, String> {
    let from = command
        .arg("from")
        .ok_or_else(|| "from is required.".to_string())?;
    let to = command
        .arg("to")
        .ok_or_else(|| "to is required.".to_string())?;
    let from_id =
        resolve_text_target(from, ctx.scene).ok_or_else(|| format!("Invalid from: {from}"))?;
    let to_id = resolve_text_target(to, ctx.scene).ok_or_else(|| format!("Invalid to: {to}"))?;
    if from_id == to_id {
        return Err("from and to must be different entities.".to_string());
    }
    let definition = definition_from_command(command, "item");
    definition
        .validate()
        .map_err(|error| format!("invalid item definition: {error}"))?;
    let count = count_arg(command, 1)?;
    let mut source = ctx
        .scene
        .get(from_id)
        .and_then(|node| node.container.clone())
        .ok_or_else(|| "from has no container.".to_string())?;
    let mut destination = ctx
        .scene
        .get(to_id)
        .and_then(|node| node.container.clone())
        .ok_or_else(|| "to has no container.".to_string())?;
    if !source.transfer_to(&mut destination, &definition, count) {
        return Err("transfer was rejected.".to_string());
    }
    if let Some(node) = ctx.scene.get_mut(from_id) {
        node.container = Some(source);
    }
    if let Some(node) = ctx.scene.get_mut(to_id) {
        node.container = Some(destination.clone());
    }
    Ok(CommandOutput::changed(
        format!("Transferred {count} {}", definition.id),
        Vec::new(),
        json!({"ok": true, "from": from, "to": to, "count": count}),
    ))
}

pub(super) fn execute(command: &ParsedCommand, ctx: &mut GameCommandContext<'_>) -> CommandOutput {
    let result = match command.name.as_str() {
        "inventory.inspect" => inspect(command, ctx),
        "inventory.item.attach" => attach_item(command, ctx),
        "inventory.item.remove" => remove_item(command, ctx),
        "inventory.container.attach" => attach_container(command, ctx),
        "inventory.container.remove" => remove_container(command, ctx),
        "inventory.add" => add_units(command, ctx),
        "inventory.remove" => remove_units(command, ctx),
        "inventory.transfer" => transfer_units(command, ctx),
        other => Err(format!("unknown inventory command '{other}'")),
    };
    result.unwrap_or_else(|error| CommandOutput::error(&command.name, error))
}
