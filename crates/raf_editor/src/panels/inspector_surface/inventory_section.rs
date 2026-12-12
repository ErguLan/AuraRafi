//! Inventory Inspector section: item instance and container authoring.
//!
//! Read-only rows always reflect the live components. Text commits and
//! attach/remove buttons follow the existing Inspector command pattern
//! (`inspector.inventory.*`); the editor host maps those commands onto
//! CommandBus transactions. This surface only builds retained UI nodes.

use super::components::{action_button, metadata_key_line, metadata_line};
use super::fields::section_label;
use super::*;

fn inventory_text_input(
    id: &str,
    value: &str,
    placeholder_key: &str,
    submit_command: String,
) -> UiNode {
    UiNode::text_input(
        id,
        UiTextInput {
            value_key: id.to_string(),
            placeholder_key: Some(placeholder_key.to_string()),
            max_length: 512,
            multiline: false,
            password: false,
            submit_command: Some(submit_command),
        },
    )
    .with_class("inspector-input")
    .with_text_value(value.to_string())
    .with_layout(UiLayout::fixed(0.0, 28.0).with_width_mode(UiSizeMode::Fill))
    .focusable()
}

pub(super) fn inventory_section(
    palette: StudioUiPalette,
    id: SceneNodeId,
    node: &raf_core::scene::SceneNode,
) -> UiNode {
    let node_id = id.0;
    let mut section = UiNode::new("inspector.inventory", UiNodeKind::Panel)
        .with_layout(UiLayout {
            flow: UiFlow::Column,
            gap: 4.0,
            ..UiLayout::fit_content().with_width_mode(UiSizeMode::Fill)
        })
        .with_child(section_label(palette, "app.inventory_section"));

    match node.item.as_ref() {
        Some(item) => {
            let definition = item.definition_data.as_ref();
            section = section
                .with_child(section_label(palette, "app.item_section"))
                .with_child(metadata_line(
                    palette,
                    "app.inventory_reference",
                    &item.definition,
                ))
                .with_child(metadata_line(
                    palette,
                    "app.item_count",
                    &item.count.to_string(),
                ))
                .with_child(metadata_line(
                    palette,
                    "app.item_quality",
                    &format!("{:.2}", item.quality),
                ))
                .with_child(metadata_line(
                    palette,
                    "app.item_price",
                    &definition
                        .map(|value| format!("{:.2}", value.price))
                        .unwrap_or_else(|| "-".to_string()),
                ))
                .with_child(metadata_line(
                    palette,
                    "app.item_barcode",
                    definition
                        .map(|value| value.barcode.as_str())
                        .filter(|value| !value.is_empty())
                        .unwrap_or("-"),
                ))
                .with_child(inventory_text_input(
                    "inspector.inventory.definition.text",
                    &item.definition,
                    "app.inventory_reference",
                    format!("inspector.inventory.commit:definition:{node_id}"),
                ))
                .with_child(inventory_text_input(
                    "inspector.inventory.count.text",
                    &item.count.to_string(),
                    "app.item_count",
                    format!("inspector.inventory.commit:count:{node_id}"),
                ))
                .with_child(inventory_text_input(
                    "inspector.inventory.price.text",
                    &definition
                        .map(|value| format!("{:.2}", value.price))
                        .unwrap_or_default(),
                    "app.item_price",
                    format!("inspector.inventory.commit:price:{node_id}"),
                ))
                .with_child(action_button(
                    palette,
                    "inspector.inventory.item.remove",
                    "app.item_remove",
                    format!("inspector.inventory.item.remove:{node_id}"),
                ));
        }
        None => {
            section = section
                .with_child(section_label(palette, "app.inventory_no_item"))
                .with_child(action_button(
                    palette,
                    "inspector.inventory.item.attach",
                    "app.item_attach",
                    format!("inspector.inventory.item.attach:{node_id}"),
                ));
        }
    }

    match node.container.as_ref() {
        Some(container) => {
            section = section
                .with_child(section_label(palette, "app.container_section"))
                .with_child(metadata_key_line(
                    palette,
                    "app.container_allow_stack",
                    if container.allow_stack {
                        "app.yes"
                    } else {
                        "app.no"
                    },
                ))
                .with_child(section_label(palette, "app.container_slots"));
            for (index, slot) in container.slots.iter().enumerate() {
                let held = slot
                    .item
                    .as_ref()
                    .filter(|item| !item.is_empty())
                    .map(|item| format!("{} x{}", item.definition, item.count))
                    .unwrap_or_else(|| "-".to_string());
                let kind = if slot.kind.is_empty() {
                    "-"
                } else {
                    slot.kind.as_str()
                };
                section = section.with_child(
                    UiNode::new(
                        format!("inspector.inventory.slot.{index}"),
                        UiNodeKind::Label,
                    )
                    .with_text_value(format!(
                        "{kind}: {held} ({}/{})",
                        slot_item_count(slot),
                        slot.capacity
                    ))
                    .with_text_style(UiTextStyle::body(palette.tokens().text_muted))
                    .with_layout(UiLayout::fit_content()),
                );
            }
            section = section.with_child(action_button(
                palette,
                "inspector.inventory.container.remove",
                "app.container_remove",
                format!("inspector.inventory.container.remove:{node_id}"),
            ));
        }
        None => {
            section = section
                .with_child(section_label(palette, "app.inventory_no_container"))
                .with_child(action_button(
                    palette,
                    "inspector.inventory.container.attach",
                    "app.container_attach",
                    format!("inspector.inventory.container.attach:{node_id}"),
                ));
        }
    }
    section
}

fn slot_item_count(slot: &raf_core::scene::inventory::Slot) -> u32 {
    slot.item.as_ref().map_or(0, |item| item.count)
}
