//! Inventory core: item definitions, instances, containers and slots.
//!
//! Pure data plus pure transfer logic. This module knows nothing about
//! scenes, scripts or rendering: callers resolve an [`ItemDefinition`] and
//! pass it to [`Container::add`]. A failed validation never mutates a
//! container, and [`Container::transfer_to`] is atomic: either both sides
//! change or neither does.
//!
//! Definitions may be embedded in an [`ItemInstance`] (`definition_data`)
//! so a scene node that carries an item also carries everything needed to
//! price, stack and scan it. Nothing here is specific to any one game.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Maximum byte length of an item definition id.
pub const MAX_ITEM_ID_BYTES: usize = 128;
/// Maximum byte length of an item display-name localization key.
pub const MAX_ITEM_NAME_KEY_BYTES: usize = 128;
/// Maximum byte length of an item barcode.
pub const MAX_ITEM_BARCODE_BYTES: usize = 64;
/// Maximum byte length of a definition reference (id or project path).
pub const MAX_ITEM_REF_BYTES: usize = 512;
/// Maximum byte length of a mesh reference in a definition.
pub const MAX_ITEM_MESH_REF_BYTES: usize = 512;
/// Maximum accepted price. Prices are unitless amounts in the caller's currency.
pub const MAX_ITEM_PRICE: f32 = 1.0e9;
/// Maximum accepted item weight in kilograms.
pub const MAX_ITEM_WEIGHT_KG: f32 = 1.0e6;
/// Maximum units in one stack or one slot.
pub const MAX_ITEM_COUNT: u32 = 1_000_000;
/// Maximum slot kinds one definition may declare.
pub const MAX_ITEM_SLOT_KINDS: usize = 32;
/// Maximum byte length of one slot kind, definition id entry or custom key.
pub const MAX_ITEM_KIND_BYTES: usize = 64;
/// Maximum slots one container may own.
pub const MAX_CONTAINER_SLOTS: usize = 512;
/// Maximum accepted kinds one slot may declare.
pub const MAX_SLOT_ACCEPTED_KINDS: usize = 32;
/// Maximum custom entries on a definition or an instance.
pub const MAX_ITEM_CUSTOM_ENTRIES: usize = 64;
/// Maximum byte length of one custom value.
pub const MAX_ITEM_CUSTOM_VALUE_BYTES: usize = 512;

/// Stable definition of one kind of item.
///
/// `id` is the identity scripts and containers use. `name_key` is a
/// localization key for display names. `slot_kinds` lists the slot kinds
/// this item may occupy (for example `hand`, `bag` or `toolbelt`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemDefinition {
    /// Stable identity. Never derived from the display name.
    pub id: String,
    /// Localization key for the display name. Empty means untranslated data.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name_key: String,
    /// Unit price in the caller's currency. Zero means unpriced.
    pub price: f32,
    /// Optional barcode or scan code. Empty means unscannable.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub barcode: String,
    /// Maximum units per stack. Zero is invalid; use one for unstackable items.
    pub max_stack: u32,
    /// Unit weight in kilograms.
    pub weight_kg: f32,
    /// Slot kinds this item may occupy.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slot_kinds: Vec<String>,
    /// Optional project-relative mesh document. Mutually exclusive in spirit
    /// with `primitive`; an author sets at most one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh_ref: Option<String>,
    /// Optional primitive slug (`cube`, `sphere`, ...), mirroring the script
    /// primitive vocabulary. `None` when `mesh_ref` is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub primitive: Option<String>,
    /// Open game data. Keys and values are bounded strings; games that need
    /// numbers encode them as text and parse explicitly.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, String>,
}

impl Default for ItemDefinition {
    fn default() -> Self {
        Self {
            id: String::new(),
            name_key: String::new(),
            price: 0.0,
            barcode: String::new(),
            max_stack: 1,
            weight_kg: 0.0,
            slot_kinds: Vec::new(),
            mesh_ref: None,
            primitive: None,
            custom: BTreeMap::new(),
        }
    }
}

const PRIMITIVE_SLUGS: [&str; 10] = [
    "empty", "cube", "sphere", "plane", "cylinder", "capsule", "wedge", "torus", "prism",
    "sphere2d",
];

impl ItemDefinition {
    /// Definition with an id and otherwise default values.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    /// Whether this definition uses the given slot kind (case-insensitive).
    pub fn accepts_kind(&self, kind: &str) -> bool {
        self.slot_kinds
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(kind.trim()))
    }

    /// Finite/range checks mirroring `material.rs` validation style.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.is_empty() || self.id.len() > MAX_ITEM_ID_BYTES {
            return Err(format!(
                "Item definition id must be 1..={MAX_ITEM_ID_BYTES} bytes."
            ));
        }
        if has_control(&self.id) {
            return Err("Item definition id contains control characters.".to_string());
        }
        if self.name_key.len() > MAX_ITEM_NAME_KEY_BYTES || has_control(&self.name_key) {
            return Err(format!(
                "Item name key must be within {MAX_ITEM_NAME_KEY_BYTES} bytes without controls."
            ));
        }
        if !self.price.is_finite() || !(0.0..=MAX_ITEM_PRICE).contains(&self.price) {
            return Err(format!(
                "Item price must be finite and within 0..{MAX_ITEM_PRICE}."
            ));
        }
        if self.barcode.len() > MAX_ITEM_BARCODE_BYTES || has_control(&self.barcode) {
            return Err(format!(
                "Item barcode must be within {MAX_ITEM_BARCODE_BYTES} bytes without controls."
            ));
        }
        if self.max_stack == 0 || self.max_stack > MAX_ITEM_COUNT {
            return Err(format!(
                "Item max stack must be within 1..{MAX_ITEM_COUNT}."
            ));
        }
        if !self.weight_kg.is_finite() || !(0.0..=MAX_ITEM_WEIGHT_KG).contains(&self.weight_kg) {
            return Err(format!(
                "Item weight must be finite and within 0..{MAX_ITEM_WEIGHT_KG} kg."
            ));
        }
        if self.slot_kinds.len() > MAX_ITEM_SLOT_KINDS {
            return Err(format!(
                "Item declares {} slot kinds; the budget is {MAX_ITEM_SLOT_KINDS}.",
                self.slot_kinds.len()
            ));
        }
        for kind in &self.slot_kinds {
            validate_kind_token(kind, "Item slot kind")?;
        }
        if let Some(mesh_ref) = self.mesh_ref.as_deref() {
            validate_project_relative(mesh_ref, "Item mesh", MAX_ITEM_MESH_REF_BYTES)?;
        }
        if let Some(primitive) = self.primitive.as_deref() {
            let slug = primitive.trim().to_ascii_lowercase();
            if !PRIMITIVE_SLUGS.contains(&slug.as_str()) {
                return Err(format!(
                    "Item primitive '{primitive}' is not a known primitive slug."
                ));
            }
        }
        validate_custom(&self.custom)?;
        Ok(())
    }
}

/// One concrete stack of items of a single definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ItemInstance {
    /// Definition id or project path this stack belongs to.
    pub definition: String,
    /// Units in this stack. Zero means an empty husk kept for authoring.
    pub count: u32,
    /// Condition in `0..=1` where one is pristine.
    pub quality: f32,
    /// Optional embedded definition snapshot. When present it is the
    /// registry entry for `definition`; when absent the caller resolves the
    /// definition by id. Embedded on add so pricing and scanning keep
    /// working without a separate registry node.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition_data: Option<ItemDefinition>,
    /// Open per-stack game data (durability, owner, paint, ...).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub custom: BTreeMap<String, String>,
}

impl Default for ItemInstance {
    fn default() -> Self {
        Self {
            definition: String::new(),
            count: 1,
            quality: 1.0,
            definition_data: None,
            custom: BTreeMap::new(),
        }
    }
}

impl ItemInstance {
    /// One pristine unit of `definition`.
    pub fn new(definition: impl Into<String>) -> Self {
        Self {
            definition: definition.into(),
            ..Self::default()
        }
    }

    /// `count` pristine units of `definition` with the definition embedded.
    pub fn with_definition(definition: ItemDefinition, count: u32) -> Self {
        Self {
            definition: definition.id.clone(),
            count,
            quality: 1.0,
            definition_data: Some(definition),
            custom: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Finite/range checks mirroring `material.rs` validation style.
    pub fn validate(&self) -> Result<(), String> {
        if self.definition.is_empty() || self.definition.len() > MAX_ITEM_REF_BYTES {
            return Err(format!(
                "Item instance definition must be 1..={MAX_ITEM_REF_BYTES} bytes."
            ));
        }
        if has_control(&self.definition) {
            return Err("Item instance definition contains control characters.".to_string());
        }
        if self.count > MAX_ITEM_COUNT {
            return Err(format!(
                "Item instance count must be within 0..{MAX_ITEM_COUNT}."
            ));
        }
        if !self.quality.is_finite() || !(0.0..=1.0).contains(&self.quality) {
            return Err("Item quality must be finite and within 0..1.".to_string());
        }
        if let Some(definition) = self.definition_data.as_ref() {
            definition.validate()?;
            if definition.id != self.definition && !self.definition.ends_with(&definition.id) {
                return Err(
                    "Embedded item definition id does not match the instance definition."
                        .to_string(),
                );
            }
        }
        validate_custom(&self.custom)
    }
}

/// One addressed place inside a [`Container`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Slot {
    /// Role of this slot (`hand`, `bag`, ...). Empty means generic.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// Maximum units this slot may hold, further capped by the definition
    /// stack limit. Zero is invalid in validated data.
    pub capacity: u32,
    /// Kinds this slot accepts. Empty accepts any definition.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub accepted_kinds: Vec<String>,
    /// Stack currently in this slot. `None` means empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemInstance>,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            kind: String::new(),
            capacity: 1,
            accepted_kinds: Vec::new(),
            item: None,
        }
    }
}

fn default_slot_capacity() -> u32 {
    1
}

impl Slot {
    /// Empty generic slot holding at most `capacity` units.
    pub fn new(kind: impl Into<String>, capacity: u32) -> Self {
        Self {
            kind: kind.into(),
            capacity,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.item.as_ref().map_or(true, |item| item.is_empty())
    }

    /// Units currently held of `definition`.
    pub fn count_of(&self, definition: &str) -> u32 {
        match self.item.as_ref() {
            Some(item) if item.definition == definition => item.count,
            _ => 0,
        }
    }

    /// Whether this slot may receive a stack of `definition`.
    pub fn accepts(&self, definition: &ItemDefinition) -> bool {
        if self.accepted_kinds.is_empty() {
            return true;
        }
        self.accepted_kinds.iter().any(|candidate| {
            candidate.eq_ignore_ascii_case(definition.id.as_str())
                || definition.accepts_kind(candidate)
        })
    }

    /// Effective per-slot unit limit for `definition`.
    pub fn stack_limit(&self, definition: &ItemDefinition) -> u32 {
        let by_definition = if definition.max_stack == 0 {
            self.capacity
        } else {
            definition.max_stack
        };
        self.capacity.min(by_definition)
    }

    /// Units this slot can still take of `definition`.
    pub fn free_for(&self, definition: &ItemDefinition, allow_stack: bool) -> u32 {
        if !self.accepts(definition) {
            return 0;
        }
        match self.item.as_ref() {
            None => self.stack_limit(definition),
            Some(item) if item.is_empty() => self.stack_limit(definition),
            Some(item) if item.definition == definition.id => {
                if allow_stack {
                    self.stack_limit(definition).saturating_sub(item.count)
                } else {
                    0
                }
            }
            Some(_) => 0,
        }
    }

    /// Finite/range checks mirroring `material.rs` validation style.
    pub fn validate(&self) -> Result<(), String> {
        if self.kind.len() > MAX_ITEM_KIND_BYTES || has_control(&self.kind) {
            return Err(format!(
                "Slot kind must be within {MAX_ITEM_KIND_BYTES} bytes without controls."
            ));
        }
        if self.capacity == 0 || self.capacity > MAX_ITEM_COUNT {
            return Err(format!("Slot capacity must be within 1..{MAX_ITEM_COUNT}."));
        }
        if self.accepted_kinds.len() > MAX_SLOT_ACCEPTED_KINDS {
            return Err(format!(
                "Slot declares {} accepted kinds; the budget is {MAX_SLOT_ACCEPTED_KINDS}.",
                self.accepted_kinds.len()
            ));
        }
        for kind in &self.accepted_kinds {
            validate_kind_token(kind, "Slot accepted kind")?;
        }
        if let Some(item) = self.item.as_ref() {
            item.validate()?;
            if item.count > self.capacity {
                return Err("Slot item count exceeds the slot capacity.".to_string());
            }
        }
        Ok(())
    }
}

/// Ordered set of slots owned by one entity (a bag, a machine, a body...).
///
/// `allow_stack` controls whether adding units of a definition tops up an
/// existing stack in a slot. When false, only empty slots receive new units
/// (each still up to its own capacity). All mutating methods validate first
/// and never partially mutate on invalid input; [`Self::add`] may still add
/// fewer units than requested and reports the remainder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Container {
    /// Slots in authoring order. Order is the fill order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
    /// Whether new units may top up an existing stack of the same definition.
    #[serde(default = "default_allow_stack")]
    pub allow_stack: bool,
}

impl Default for Container {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            allow_stack: true,
        }
    }
}

fn default_allow_stack() -> bool {
    true
}

impl Container {
    /// Container with the given slots.
    pub fn new(slots: Vec<Slot>, allow_stack: bool) -> Self {
        Self { slots, allow_stack }
    }

    pub fn is_empty(&self) -> bool {
        self.slots.iter().all(Slot::is_empty)
    }

    /// Total units held of `definition` across all slots.
    pub fn count(&self, definition: &str) -> u32 {
        self.slots.iter().fold(0_u32, |total, slot| {
            total.saturating_add(slot.count_of(definition))
        })
    }

    /// Whether at least `count` units of `definition` are held.
    pub fn has(&self, definition: &str, count: u32) -> bool {
        self.count(definition) >= count
    }

    /// Units that could still be added of `definition` without exceeding any
    /// slot, stack or acceptance rule.
    pub fn free_capacity(&self, definition: &ItemDefinition) -> u32 {
        self.slots.iter().fold(0_u32, |total, slot| {
            total.saturating_add(slot.free_for(definition, self.allow_stack))
        })
    }

    /// Whether `count` units of `definition` would fully fit. Pure check:
    /// never mutates.
    pub fn can_add(&self, definition: &ItemDefinition, count: u32) -> bool {
        definition.validate().is_ok() && count <= self.free_capacity(definition)
    }

    /// Atomic precheck used before a cross-container transfer.
    pub fn transfer_precheck(&self, definition: &ItemDefinition, count: u32) -> bool {
        self.can_add(definition, count)
    }

    /// Add up to `count` units of `definition`; returns the remainder that
    /// did not fit. Invalid definitions, quality outside `0..=1` or a zero
    /// count return `count` unchanged and mutate nothing. New stacks embed
    /// the definition; topping up an existing stack keeps its quality.
    pub fn add(&mut self, definition: &ItemDefinition, count: u32, quality: f32) -> u32 {
        if count == 0
            || definition.validate().is_err()
            || !quality.is_finite()
            || !(0.0..=1.0).contains(&quality)
        {
            return count;
        }
        let mut remaining = count;
        for slot in &mut self.slots {
            if remaining == 0 {
                break;
            }
            let free = slot.free_for(definition, self.allow_stack);
            if free == 0 {
                continue;
            }
            let take = free.min(remaining);
            match slot.item.as_mut() {
                Some(item) if !item.is_empty() && item.definition == definition.id => {
                    item.count = item.count.saturating_add(take);
                }
                occupied => {
                    let _ = occupied;
                    slot.item = Some(ItemInstance {
                        definition: definition.id.clone(),
                        count: take,
                        quality,
                        definition_data: Some(definition.clone()),
                        custom: BTreeMap::new(),
                    });
                }
            }
            remaining -= take;
        }
        remaining
    }

    /// Remove exactly `count` units of `definition`. Returns false without
    /// mutating anything when fewer than `count` units are held.
    pub fn remove(&mut self, definition: &str, count: u32) -> bool {
        if count == 0 {
            return true;
        }
        if !self.has(definition, count) {
            return false;
        }
        let mut remaining = count;
        for slot in &mut self.slots {
            if remaining == 0 {
                break;
            }
            let Some(item) = slot.item.as_mut() else {
                continue;
            };
            if item.definition != definition {
                continue;
            }
            let take = item.count.min(remaining);
            item.count -= take;
            remaining -= take;
            if item.count == 0 {
                slot.item = None;
            }
        }
        remaining == 0
    }

    /// Atomically move `count` units from this container to `dst`. Either
    /// both containers change or neither does.
    pub fn transfer_to(
        &mut self,
        dst: &mut Container,
        definition: &ItemDefinition,
        count: u32,
    ) -> bool {
        if count == 0 {
            return true;
        }
        if definition.validate().is_err()
            || !self.has(definition.id.as_str(), count)
            || !dst.transfer_precheck(definition, count)
        {
            return false;
        }
        let mut source = self.clone();
        let mut target = dst.clone();
        if !source.remove(definition.id.as_str(), count) {
            return false;
        }
        // Quality of the moved units: first matching stack wins, else pristine.
        let quality = source
            .slots
            .iter()
            .filter_map(|slot| slot.item.as_ref())
            .find(|item| item.definition == definition.id)
            .map_or(1.0, |item| item.quality);
        if target.add(definition, count, quality) != 0 {
            return false;
        }
        *self = source;
        *dst = target;
        true
    }

    /// Finite/range checks mirroring `material.rs` validation style.
    pub fn validate(&self) -> Result<(), String> {
        if self.slots.len() > MAX_CONTAINER_SLOTS {
            return Err(format!(
                "Container declares {} slots; the budget is {MAX_CONTAINER_SLOTS}.",
                self.slots.len()
            ));
        }
        for slot in &self.slots {
            slot.validate()?;
        }
        Ok(())
    }
}

fn has_control(value: &str) -> bool {
    value.chars().any(char::is_control)
}

fn validate_kind_token(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > MAX_ITEM_KIND_BYTES || has_control(value) {
        return Err(format!(
            "{label} '{value}' must be 1..={MAX_ITEM_KIND_BYTES} bytes without controls."
        ));
    }
    Ok(())
}

fn validate_custom(custom: &BTreeMap<String, String>) -> Result<(), String> {
    if custom.len() > MAX_ITEM_CUSTOM_ENTRIES {
        return Err(format!(
            "Item custom data declares {} entries; the budget is {MAX_ITEM_CUSTOM_ENTRIES}.",
            custom.len()
        ));
    }
    for (key, value) in custom {
        if key.is_empty() || key.len() > MAX_ITEM_KIND_BYTES || has_control(key) {
            return Err("Item custom key must be 1..=64 bytes without controls.".to_string());
        }
        if value.len() > MAX_ITEM_CUSTOM_VALUE_BYTES || has_control(value) {
            return Err(format!(
                "Item custom value for '{key}' must be within {MAX_ITEM_CUSTOM_VALUE_BYTES} bytes without controls."
            ));
        }
    }
    Ok(())
}

fn validate_project_relative(reference: &str, label: &str, max_bytes: usize) -> Result<(), String> {
    if reference.is_empty() {
        return Err(format!("{label} reference must not be empty."));
    }
    if reference.len() > max_bytes {
        return Err(format!("{label} reference exceeds {max_bytes} bytes."));
    }
    if has_control(reference) {
        return Err(format!("{label} reference contains control characters."));
    }
    if reference.starts_with('/')
        || reference.contains('\\')
        || reference.contains(':')
        || reference
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(format!(
            "{label} reference '{reference}' must be project-relative without traversal components."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apple() -> ItemDefinition {
        ItemDefinition {
            id: "apple".into(),
            price: 3.0,
            barcode: "111".into(),
            max_stack: 5,
            slot_kinds: vec!["food".into()],
            ..ItemDefinition::default()
        }
    }

    fn bag() -> Container {
        Container::new(
            vec![
                Slot::new("bag", 10),
                Slot {
                    kind: "hand".into(),
                    capacity: 1,
                    accepted_kinds: vec!["food".into()],
                    item: None,
                },
            ],
            true,
        )
    }

    #[test]
    fn add_stacks_and_reports_remainder() {
        let mut bag = bag();
        assert_eq!(bag.free_capacity(&apple()), 6);
        assert_eq!(bag.add(&apple(), 7, 1.0), 1);
        assert_eq!(bag.count("apple"), 6);
        // First slot is capped by max_stack 5, second by capacity 1.
        assert_eq!(bag.add(&apple(), 3, 1.0), 3);
        assert!(bag.has("apple", 6));
        assert!(!bag.has("apple", 7));
    }

    #[test]
    fn remove_is_atomic() {
        let mut bag = bag();
        bag.add(&apple(), 4, 1.0);
        assert!(!bag.remove("apple", 5));
        assert_eq!(bag.count("apple"), 4);
        assert!(bag.remove("apple", 4));
        assert_eq!(bag.count("apple"), 0);
        assert!(bag.is_empty());
    }

    #[test]
    fn transfer_is_atomic_on_failure() {
        let mut source = bag();
        let mut target = bag();
        source.add(&apple(), 3, 1.0);
        let source_before = source.clone();
        let target_before = target.clone();
        assert!(!source.transfer_to(&mut target, &apple(), 7));
        assert_eq!(source, source_before);
        assert_eq!(target, target_before);
        assert!(source.transfer_to(&mut target, &apple(), 3));
        assert_eq!(source.count("apple"), 0);
        assert_eq!(target.count("apple"), 3);
    }

    #[test]
    fn invalid_input_never_mutates() {
        let mut bag = bag();
        let before = bag.clone();
        let mut bad = apple();
        bad.price = f32::NAN;
        assert_eq!(bag.add(&bad, 2, 1.0), 2);
        assert_eq!(bag.add(&apple(), 2, f32::NAN), 2);
        assert_eq!(bag, before);
        assert!(apple().validate().is_ok());
        assert!(bag.validate().is_ok());
    }
}
