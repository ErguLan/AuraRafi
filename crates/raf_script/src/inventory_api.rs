//! Inventory and grab service over the shared Host API.
//!
//! Every operation resolves handles through [`NodeHandle::resolve`] and
//! mutates only scene components owned by `raf_core::scene::inventory`.
//! Transfers are atomic: both containers are cloned, mutated, and written
//! back only when the whole move fits. Grab attach rolls back to the exact
//! pre-grab state when any step fails.
//!
//! Persistence limitation (deliberate, not hidden): progress helpers store
//! per-definition counts keyed by entity UUID strings. Restoring entities
//! after a load is the game script's job via `inv_apply_counts`; the engine
//! does not rebuild scene entities from progress data.

use crate::{NodeHandle, ScriptContext, ScriptError, ScriptResult, ScriptValue};
use glam::Vec3;
use raf_core::scene::inventory::{Container, ItemDefinition, ItemInstance};
use raf_core::scene::joint::JointKind;
use raf_core::scene::{RigidBodyType, SceneNodeId, VariableValue};
use std::collections::BTreeMap;
use uuid::Uuid;

fn invalid(message: &str) -> ScriptError {
    ScriptError::InvalidArgument(message.into())
}

/// Result of a successful barcode scan.
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryScanHit {
    /// Container (or item node) holding the scanned stack.
    pub container: NodeHandle,
    /// Definition id of the scanned stack.
    pub definition: String,
    /// Units in the scanned stack.
    pub count: u32,
    /// Barcode that matched.
    pub barcode: String,
}

fn valid_count(count: u32) -> ScriptResult<()> {
    if count > raf_core::scene::inventory::MAX_ITEM_COUNT {
        return Err(invalid("Item count exceeds the supported range"));
    }
    Ok(())
}

fn valid_definition_ref(definition: &str) -> ScriptResult<&str> {
    let definition = definition.trim();
    if definition.is_empty() || definition.len() > raf_core::scene::inventory::MAX_ITEM_REF_BYTES {
        return Err(invalid("Item definition reference is empty or too long"));
    }
    Ok(definition)
}

/// Embedded definition of one instance, else the first matching definition
/// registered (embedded) anywhere in the graph.
fn definition_for_instance(
    ctx: &ScriptContext<'_>,
    instance: &ItemInstance,
) -> Option<ItemDefinition> {
    if let Some(definition) = instance.definition_data.as_ref() {
        return Some(definition.clone());
    }
    find_definition(ctx, &instance.definition)
}

fn find_definition(ctx: &ScriptContext<'_>, definition: &str) -> Option<ItemDefinition> {
    for (id, node) in ctx.scene.iter() {
        if !ctx.scene.is_valid_node(id) {
            continue;
        }
        if let Some(item) = node.item.as_ref() {
            if let Some(embedded) = item.definition_data.as_ref() {
                if embedded.id == definition {
                    return Some(embedded.clone());
                }
            }
        }
        if let Some(container) = node.container.as_ref() {
            for slot in &container.slots {
                if let Some(item) = slot.item.as_ref() {
                    if let Some(embedded) = item.definition_data.as_ref() {
                        if embedded.id == definition {
                            return Some(embedded.clone());
                        }
                    }
                }
            }
        }
    }
    None
}

fn resolve_definition(ctx: &ScriptContext<'_>, definition: &str) -> ScriptResult<ItemDefinition> {
    let definition = valid_definition_ref(definition)?;
    find_definition(ctx, definition).ok_or_else(|| {
        invalid("Unknown item definition; embed an ItemDefinition on an item node first")
    })
}

fn container_mut<'a>(
    ctx: &'a mut ScriptContext<'_>,
    handle: NodeHandle,
) -> ScriptResult<&'a mut Container> {
    let id = handle.resolve(ctx)?;
    ctx.scene
        .get_mut(id)
        .ok_or(ScriptError::InvalidHandle(handle.raw()))?
        .container
        .as_mut()
        .ok_or_else(|| invalid("Entity has no inventory container"))
}

fn container_ref<'a>(
    ctx: &'a ScriptContext<'_>,
    handle: NodeHandle,
) -> ScriptResult<&'a Container> {
    let id = handle.resolve(ctx)?;
    ctx.scene
        .get(id)
        .ok_or(ScriptError::InvalidHandle(handle.raw()))?
        .container
        .as_ref()
        .ok_or_else(|| invalid("Entity has no inventory container"))
}

impl ScriptContext<'_> {
    /// Units of `definition` held by a container, or by the item component
    /// of a single-item entity.
    pub fn inv_count(&self, container: NodeHandle, definition: &str) -> ScriptResult<u32> {
        let definition = valid_definition_ref(definition)?;
        let id = container.resolve(self)?;
        let node = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(container.raw()))?;
        if let Some(container) = node.container.as_ref() {
            return Ok(container.count(definition));
        }
        if let Some(item) = node.item.as_ref() {
            return Ok(if item.definition == definition {
                item.count
            } else {
                0
            });
        }
        Err(invalid("Entity has no inventory container or item"))
    }

    /// Whether `container` holds at least `count` units of `definition`.
    pub fn inv_has(
        &self,
        container: NodeHandle,
        definition: &str,
        count: u32,
    ) -> ScriptResult<bool> {
        valid_count(count)?;
        Ok(self.inv_count(container, definition)? >= count)
    }

    /// Add up to `count` units of `definition` at `quality`; returns the
    /// remainder that did not fit. Unknown definitions are an error, never a
    /// silently invented stack limit.
    pub fn inv_add(
        &mut self,
        container: NodeHandle,
        definition: &str,
        count: u32,
        quality: f32,
    ) -> ScriptResult<u32> {
        valid_count(count)?;
        if !quality.is_finite() || !(0.0..=1.0).contains(&quality) {
            return Err(invalid("Item quality must be finite and within 0..1"));
        }
        let definition = resolve_definition(self, definition)?;
        if count == 0 {
            return Ok(0);
        }
        let id = container.resolve(self)?;
        let has_container = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(container.raw()))?
            .container
            .is_some();
        if has_container {
            Ok(container_mut(self, container)?.add(&definition, count, quality))
        } else {
            let node = self
                .scene
                .get_mut(id)
                .ok_or(ScriptError::InvalidHandle(container.raw()))?;
            let item = node
                .item
                .as_mut()
                .ok_or_else(|| invalid("Entity has no inventory container or item"))?;
            if item.definition != definition.id {
                return Err(invalid("Item entity holds a different definition"));
            }
            let room = definition.max_stack.saturating_sub(item.count);
            let accepted = room.min(count);
            item.count = item.count.saturating_add(accepted);
            Ok(count - accepted)
        }
    }

    /// Remove exactly `count` units. Returns false without mutating anything
    /// when the container holds fewer units.
    pub fn inv_remove(
        &mut self,
        container: NodeHandle,
        definition: &str,
        count: u32,
    ) -> ScriptResult<bool> {
        valid_count(count)?;
        let definition = valid_definition_ref(definition)?;
        let id = container.resolve(self)?;
        let has_container = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(container.raw()))?
            .container
            .is_some();
        if has_container {
            Ok(container_mut(self, container)?.remove(definition, count))
        } else {
            let node = self
                .scene
                .get_mut(id)
                .ok_or(ScriptError::InvalidHandle(container.raw()))?;
            let item = node
                .item
                .as_mut()
                .ok_or_else(|| invalid("Entity has no inventory container or item"))?;
            if item.definition != definition || item.count < count {
                return Ok(false);
            }
            item.count -= count;
            Ok(true)
        }
    }

    /// Atomically move `count` units between two containers. Both sides are
    /// cloned and prechecked; on any failure neither side changes.
    pub fn inv_transfer(
        &mut self,
        source: NodeHandle,
        target: NodeHandle,
        definition: &str,
        count: u32,
    ) -> ScriptResult<bool> {
        valid_count(count)?;
        let definition_ref = resolve_definition(self, definition)?;
        let source_id = source.resolve(self)?;
        let target_id = target.resolve(self)?;
        if source_id == target_id {
            return Ok(count == 0);
        }
        let mut source_container = container_ref(self, source)?.clone();
        let mut target_container = container_ref(self, target)?.clone();
        let moved = source_container.transfer_to(&mut target_container, &definition_ref, count);
        if moved {
            *container_mut(self, source)? = source_container;
            *container_mut(self, target)? = target_container;
        }
        Ok(moved)
    }

    /// First stack (scene order) whose resolved definition barcode equals
    /// `barcode`. Containers are scanned slot by slot; single-item entities
    /// are scanned as one stack.
    pub fn inv_scan(&self, barcode: &str) -> ScriptResult<Option<InventoryScanHit>> {
        let barcode = barcode.trim();
        if barcode.is_empty() || barcode.len() > raf_core::scene::inventory::MAX_ITEM_BARCODE_BYTES
        {
            return Err(invalid("Barcode is empty or too long"));
        }
        for (id, node) in self.scene.iter() {
            if !self.scene.is_valid_node(id) {
                continue;
            }
            if let Some(container) = node.container.as_ref() {
                for slot in &container.slots {
                    let Some(item) = slot.item.as_ref().filter(|item| !item.is_empty()) else {
                        continue;
                    };
                    let Some(definition) = definition_for_instance(self, item) else {
                        continue;
                    };
                    if definition.barcode == barcode {
                        return Ok(Some(InventoryScanHit {
                            container: NodeHandle::scoped(id, self),
                            definition: item.definition.clone(),
                            count: item.count,
                            barcode: barcode.to_string(),
                        }));
                    }
                }
            }
            if let Some(item) = node.item.as_ref().filter(|item| !item.is_empty()) {
                if let Some(definition) = definition_for_instance(self, item) {
                    if definition.barcode == barcode {
                        return Ok(Some(InventoryScanHit {
                            container: NodeHandle::scoped(id, self),
                            definition: item.definition.clone(),
                            count: item.count,
                            barcode: barcode.to_string(),
                        }));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Sum of `count * price` over every stack. Stacks whose definition
    /// cannot be resolved contribute nothing (they were never registered).
    pub fn inv_total_value(&self, container: NodeHandle) -> ScriptResult<f64> {
        let id = container.resolve(self)?;
        let node = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(container.raw()))?;
        let mut total = 0.0_f64;
        if let Some(container) = node.container.as_ref() {
            for slot in &container.slots {
                if let Some(item) = slot.item.as_ref().filter(|item| !item.is_empty()) {
                    if let Some(definition) = definition_for_instance(self, item) {
                        total += f64::from(item.count) * f64::from(definition.price);
                    }
                }
            }
            return Ok(total);
        }
        if let Some(item) = node.item.as_ref().filter(|item| !item.is_empty()) {
            if let Some(definition) = definition_for_instance(self, item) {
                total += f64::from(item.count) * f64::from(definition.price);
            }
            return Ok(total);
        }
        Err(invalid("Entity has no inventory container or item"))
    }

    /// Persist aggregate counts of `container` into progress storage.
    ///
    /// Keys are `inventory:<entity-uuid>:<definition>` (Int counts) plus an
    /// `inventory:<entity-uuid>:__defs__` index list, so loading never needs
    /// a handle. Returns the number of definition entries written.
    ///
    /// Limitation: this stores counts only. Rebuilding stacks after a load
    /// is the game script's responsibility via [`Self::inv_apply_counts`].
    pub fn inv_save_progress(&mut self, container: NodeHandle) -> ScriptResult<usize> {
        let id = container.resolve(self)?;
        let (uuid, counts) = {
            let node = self
                .scene
                .get(id)
                .ok_or(ScriptError::InvalidHandle(container.raw()))?;
            let container = node
                .container
                .as_ref()
                .ok_or_else(|| invalid("Entity has no inventory container"))?;
            let mut counts: BTreeMap<String, u32> = BTreeMap::new();
            for slot in &container.slots {
                if let Some(item) = slot.item.as_ref().filter(|item| !item.is_empty()) {
                    let entry = counts.entry(item.definition.clone()).or_insert(0);
                    *entry = entry.saturating_add(item.count);
                }
            }
            (node.uuid, counts)
        };
        let index_key = format!("inventory:{uuid}:__defs__");
        let defs: Vec<ScriptValue> = counts
            .keys()
            .map(|definition| ScriptValue::String(definition.clone()))
            .collect();
        self.view
            .services
            .progress
            .set(&index_key, ScriptValue::List(defs))?;
        for (definition, count) in &counts {
            let key = format!("inventory:{uuid}:{definition}");
            self.view
                .services
                .progress
                .set(&key, ScriptValue::Int(i64::from(*count)))?;
        }
        Ok(counts.len())
    }

    /// Read aggregate counts previously written by [`Self::inv_save_progress`]
    /// for the entity UUID of `container`. Pure read: mutates nothing.
    pub fn inv_load_counts(&self, container: NodeHandle) -> ScriptResult<BTreeMap<String, u32>> {
        let id = container.resolve(self)?;
        let uuid = self
            .scene
            .get(id)
            .ok_or(ScriptError::InvalidHandle(container.raw()))?
            .uuid;
        let index_key = format!("inventory:{uuid}:__defs__");
        let ScriptValue::List(entries) = self
            .view
            .services
            .progress
            .get(&index_key, ScriptValue::None)
        else {
            return Ok(BTreeMap::new());
        };
        let mut counts = BTreeMap::new();
        for entry in entries.iter().take(256) {
            let ScriptValue::String(definition) = entry else {
                continue;
            };
            let key = format!("inventory:{uuid}:{definition}");
            if let ScriptValue::Int(count) =
                self.view.services.progress.get(&key, ScriptValue::None)
            {
                if let Ok(count) = u32::try_from(count) {
                    counts.insert(definition.clone(), count);
                }
            }
        }
        Ok(counts)
    }

    /// Rebuild the stacks of `container` from loaded aggregate counts.
    /// Atomic: the rebuilt container is committed only when every count fits.
    pub fn inv_apply_counts(
        &mut self,
        container: NodeHandle,
        counts: &BTreeMap<String, u32>,
    ) -> ScriptResult<()> {
        let mut rebuilt = container_ref(self, container)?.clone();
        for slot in &mut rebuilt.slots {
            slot.item = None;
        }
        for (definition, count) in counts {
            valid_count(*count)?;
            let resolved = resolve_definition(self, definition)?;
            if rebuilt.add(&resolved, *count, 1.0) != 0 {
                return Err(invalid("Loaded inventory counts do not fit the container"));
            }
        }
        *container_mut(self, container)? = rebuilt;
        Ok(())
    }

    /// Bind one item to an authored socket. Visual sockets follow the animated
    /// hierarchy directly. Physical sockets also own a validated weld.
    pub fn grab_attach(
        &mut self,
        holder: NodeHandle,
        socket_name: &str,
        item: NodeHandle,
    ) -> ScriptResult<()> {
        let holder_id = holder.resolve(self)?;
        let item_id = item.resolve(self)?;
        if holder_id == item_id {
            return Err(invalid("Cannot grab an entity with itself"));
        }
        let socket_name = socket_name.trim();
        let socket_id = if socket_name.is_empty() {
            holder_id
        } else {
            find_socket(self.scene, holder_id, socket_name)
                .ok_or_else(|| invalid("Grab socket was not found on the holder"))?
        };
        if text_variable(self.scene, item_id, "grab.holder_uuid").is_some() {
            return Err(invalid("Item is already held"));
        }
        let item_uuid = self
            .scene
            .get(item_id)
            .ok_or(ScriptError::InvalidHandle(item.raw()))?
            .uuid;
        let holder_uuid = self
            .scene
            .get(holder_id)
            .ok_or(ScriptError::InvalidHandle(holder.raw()))?
            .uuid;
        let socket_uuid = self
            .scene
            .get(socket_id)
            .ok_or_else(|| invalid("Grab socket was deleted"))?
            .uuid;
        let socket = self
            .scene
            .get(socket_id)
            .ok_or_else(|| invalid("Missing socket"))?;
        let slot = socket
            .semantic_role
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(socket_name);
        let slot = if slot.is_empty() { "right_hand" } else { slot }.to_owned();
        let actor = self.scene.get(holder_id).unwrap();
        if !matches!(
            actor.get_variable(&slot),
            None | Some(VariableValue::Entity(None))
        ) || slot == "animation_action"
        {
            return Err(invalid("The requested socket is occupied or reserved"));
        }
        if socket
            .children
            .iter()
            .any(|id| text_variable(self.scene, *id, "grab.socket_uuid").is_some())
        {
            return Err(invalid("The socket already holds an item"));
        }
        let node = self.scene.get(item_id).unwrap();
        let weld = socket.rigid_body.enabled && node.rigid_body.enabled;
        if weld
            && (node.physics_joints.len() >= raf_core::scene::joint::MAX_JOINTS_PER_BODY
                || node
                    .physics_joints
                    .iter()
                    .any(|j| j.target == socket_uuid && j.kind == JointKind::Weld))
        {
            return Err(invalid(
                "Socket weld already exists or joint capacity exceeded",
            ));
        }
        let previous = {
            let body = &self
                .scene
                .get(item_id)
                .ok_or(ScriptError::InvalidHandle(item.raw()))?
                .rigid_body;
            PreviousBody {
                body_type: body.body_type,
                enabled: body.enabled,
                use_gravity: body.use_gravity,
                is_trigger: body.is_trigger,
                mass: if body.mass.is_finite() && body.mass > 0.0 {
                    body.mass
                } else {
                    1.0
                },
                damping: if body.damping.is_finite() && body.damping >= 0.0 {
                    body.damping
                } else {
                    0.0
                },
            }
        };
        // All fallible checks precede mutation. The socket owns the item pose.
        item.reparent(self, Some(NodeHandle::scoped(socket_id, self)), true)?;
        save_grab_state(self, item_id, holder_uuid, socket_uuid, &previous);
        let node = self.scene.get_mut(item_id).unwrap();
        node.position = Vec3::ZERO;
        node.rotation = Vec3::ZERO;
        node.set_variable("grab.slot", VariableValue::Text(slot.clone()));
        node.set_variable("grab.weld", VariableValue::Bool(weld));
        node.rigid_body.body_type = RigidBodyType::Kinematic;
        node.rigid_body.use_gravity = false;
        node.rigid_body.velocity = Vec3::ZERO;
        node.rigid_body.angular_velocity = Vec3::ZERO;
        node.rigid_body.force = Vec3::ZERO;
        node.rigid_body.torque = Vec3::ZERO;
        node.rigid_body.impulse = Vec3::ZERO;
        node.rigid_body.angular_impulse = Vec3::ZERO;
        if weld {
            node.physics_joints
                .push(raf_core::scene::joint::PhysicsJoint::new(
                    socket_uuid,
                    JointKind::Weld,
                    Vec3::ZERO,
                    Vec3::ZERO,
                ));
        }
        let actor = self.scene.get_mut(holder_id).unwrap();
        actor.set_variable(&slot, VariableValue::Entity(Some(item_uuid)));
        actor.set_variable("animation_action", VariableValue::Text("grab".into()));
        Ok(())
    }

    /// Release only the attachment created by grab_attach.
    pub fn grab_release(&mut self, item: NodeHandle) -> ScriptResult<()> {
        let id = item.resolve(self)?;
        let uuid = |key| text_variable(self.scene, id, key).and_then(|s| Uuid::parse_str(&s).ok());
        let holder = uuid("grab.holder_uuid").ok_or_else(|| invalid("Item is not held"))?;
        let socket = uuid("grab.socket_uuid").ok_or_else(|| invalid("Missing grab socket"))?;
        let previous =
            load_previous_body(self.scene, id).ok_or_else(|| invalid("Missing grab body state"))?;
        let slot =
            text_variable(self.scene, id, "grab.slot").unwrap_or_else(|| "right_hand".into());
        let weld = bool_variable(self.scene, id, "grab.weld").unwrap_or(false);
        item.reparent(self, None, true)?;
        let node = self.scene.get_mut(id).unwrap();
        let item_uuid = node.uuid;
        if weld {
            if let Some(index) = node
                .physics_joints
                .iter()
                .position(|j| j.kind == JointKind::Weld && j.target == socket)
            {
                node.physics_joints.remove(index);
            }
        }
        node.rigid_body.body_type = previous.body_type;
        node.rigid_body.enabled = previous.enabled;
        node.rigid_body.use_gravity = previous.use_gravity;
        node.rigid_body.is_trigger = previous.is_trigger;
        node.rigid_body.mass = previous.mass;
        node.rigid_body.damping = previous.damping;
        clear_grab_state(self, id);
        if let Some(holder_id) = find_by_uuid(self.scene, holder) {
            let still_holding = self
                .held_item(NodeHandle::scoped(holder_id, self))?
                .is_some();
            let actor = self.scene.get_mut(holder_id).unwrap();
            if matches!(actor.get_variable(&slot), Some(VariableValue::Entity(Some(value))) if *value == item_uuid)
            {
                actor.set_variable(&slot, VariableValue::Entity(None));
            }
            if !still_holding
                && matches!(actor.get_variable("animation_action"),Some(VariableValue::Text(value)) if value=="grab")
            {
                actor.set_variable("animation_action", VariableValue::Text(String::new()));
            }
        }
        Ok(())
    }

    /// Release a held dynamic item and give it an explicit world-space throw
    /// velocity. Validation happens before detaching it, so invalid requests
    /// leave the attachment intact.
    pub fn grab_throw(
        &mut self,
        item: NodeHandle,
        velocity: Vec3,
        angular_velocity: Vec3,
    ) -> ScriptResult<()> {
        if !velocity.is_finite()
            || !angular_velocity.is_finite()
            || !velocity.length_squared().is_finite()
            || !angular_velocity.length_squared().is_finite()
        {
            return Err(invalid("Throw velocities must be finite"));
        }
        let id = item.resolve(self)?;
        let previous = load_previous_body(self.scene, id)
            .ok_or_else(|| invalid("Item is not held by grab_attach"))?;
        if !previous.enabled || previous.body_type != RigidBodyType::Dynamic {
            return Err(invalid(
                "Throwing requires a held item with an enabled dynamic rigid body",
            ));
        }

        self.grab_release(item)?;
        let body = &mut self
            .scene
            .get_mut(id)
            .ok_or(ScriptError::InvalidHandle(item.raw()))?
            .rigid_body;
        body.velocity = velocity;
        body.angular_velocity = angular_velocity;
        Ok(())
    }

    pub fn held_item(&self, holder: NodeHandle) -> ScriptResult<Option<NodeHandle>> {
        let holder_id = holder.resolve(self)?;
        let node = self
            .scene
            .get(holder_id)
            .ok_or(ScriptError::InvalidHandle(holder.raw()))?;
        let uuid = node.uuid.to_string();
        let mut stack = node.children.clone();
        while let Some(id) = stack.pop() {
            let Some(child) = self.scene.get(id).filter(|_| self.scene.is_valid_node(id)) else {
                continue;
            };
            if matches!(child.get_variable("grab.holder_uuid"), Some(VariableValue::Text(value)) if value == &uuid)
            {
                return Ok(Some(NodeHandle::scoped(id, self)));
            }
            stack.extend(child.children.iter().copied());
        }
        Ok(None)
    }
}

struct PreviousBody {
    body_type: RigidBodyType,
    enabled: bool,
    use_gravity: bool,
    is_trigger: bool,
    mass: f32,
    damping: f32,
}

fn body_type_slug(kind: RigidBodyType) -> &'static str {
    match kind {
        RigidBodyType::Static => "static",
        RigidBodyType::Dynamic => "dynamic",
        RigidBodyType::Kinematic => "kinematic",
    }
}

fn body_type_from_slug(slug: &str) -> Option<RigidBodyType> {
    match slug {
        "static" => Some(RigidBodyType::Static),
        "dynamic" => Some(RigidBodyType::Dynamic),
        "kinematic" => Some(RigidBodyType::Kinematic),
        _ => None,
    }
}

fn set_var(
    scene: &mut raf_core::scene::SceneGraph,
    id: SceneNodeId,
    name: &str,
    value: VariableValue,
) {
    if let Some(node) = scene.get_mut(id) {
        node.set_variable(name, value);
    }
}

fn text_variable(
    scene: &raf_core::scene::SceneGraph,
    id: SceneNodeId,
    name: &str,
) -> Option<String> {
    match scene.get(id)?.get_variable(name) {
        Some(VariableValue::Text(value)) if !value.is_empty() => Some(value.clone()),
        _ => None,
    }
}

fn number_variable(
    scene: &raf_core::scene::SceneGraph,
    id: SceneNodeId,
    name: &str,
) -> Option<f32> {
    match scene.get(id)?.get_variable(name) {
        Some(VariableValue::Number(value)) if value.is_finite() => Some(*value),
        _ => None,
    }
}

fn bool_variable(scene: &raf_core::scene::SceneGraph, id: SceneNodeId, name: &str) -> Option<bool> {
    match scene.get(id)?.get_variable(name) {
        Some(VariableValue::Bool(value)) => Some(*value),
        _ => None,
    }
}

fn save_grab_state(
    ctx: &mut ScriptContext<'_>,
    item_id: SceneNodeId,
    holder_uuid: Uuid,
    socket_uuid: Uuid,
    previous: &PreviousBody,
) {
    set_var(
        ctx.scene,
        item_id,
        "grab.holder_uuid",
        VariableValue::Text(holder_uuid.to_string()),
    );
    set_var(
        ctx.scene,
        item_id,
        "grab.socket_uuid",
        VariableValue::Text(socket_uuid.to_string()),
    );
    set_var(
        ctx.scene,
        item_id,
        "grab.prev_body_type",
        VariableValue::Text(body_type_slug(previous.body_type).into()),
    );
    set_var(
        ctx.scene,
        item_id,
        "grab.prev_enabled",
        VariableValue::Bool(previous.enabled),
    );
    set_var(
        ctx.scene,
        item_id,
        "grab.prev_gravity",
        VariableValue::Bool(previous.use_gravity),
    );
    set_var(
        ctx.scene,
        item_id,
        "grab.prev_trigger",
        VariableValue::Bool(previous.is_trigger),
    );
    set_var(
        ctx.scene,
        item_id,
        "grab.prev_mass",
        VariableValue::Number(previous.mass),
    );
    set_var(
        ctx.scene,
        item_id,
        "grab.prev_damping",
        VariableValue::Number(previous.damping),
    );
}

fn load_previous_body(
    scene: &raf_core::scene::SceneGraph,
    item_id: SceneNodeId,
) -> Option<PreviousBody> {
    let body_type = text_variable(scene, item_id, "grab.prev_body_type")
        .and_then(|slug| body_type_from_slug(&slug))?;
    Some(PreviousBody {
        body_type,
        enabled: bool_variable(scene, item_id, "grab.prev_enabled").unwrap_or(true),
        use_gravity: bool_variable(scene, item_id, "grab.prev_gravity").unwrap_or(true),
        is_trigger: bool_variable(scene, item_id, "grab.prev_trigger").unwrap_or(false),
        mass: number_variable(scene, item_id, "grab.prev_mass").unwrap_or(1.0),
        damping: number_variable(scene, item_id, "grab.prev_damping").unwrap_or(0.0),
    })
}

fn clear_grab_state(ctx: &mut ScriptContext<'_>, item_id: SceneNodeId) {
    for name in [
        "grab.slot",
        "grab.weld",
        "grab.holder_uuid",
        "grab.socket_uuid",
        "grab.prev_body_type",
        "grab.prev_enabled",
        "grab.prev_gravity",
        "grab.prev_trigger",
        "grab.prev_mass",
        "grab.prev_damping",
    ] {
        set_var(ctx.scene, item_id, name, VariableValue::Text(String::new()));
    }
}

fn find_by_uuid(scene: &raf_core::scene::SceneGraph, uuid: Uuid) -> Option<SceneNodeId> {
    scene
        .iter()
        .find(|(id, node)| scene.is_valid_node(*id) && node.uuid == uuid)
        .map(|(id, _)| id)
}

fn find_socket(
    scene: &raf_core::scene::SceneGraph,
    holder: SceneNodeId,
    socket_name: &str,
) -> Option<SceneNodeId> {
    let mut stack: Vec<SceneNodeId> = scene.get(holder)?.children.iter().copied().collect();
    // Depth-first in authoring order: reverse so the first child pops first.
    stack.reverse();
    while let Some(id) = stack.pop() {
        let Some(node) = scene.get(id).filter(|_| scene.is_valid_node(id)) else {
            continue;
        };
        if node.name == socket_name || node.semantic_role.as_deref() == Some(socket_name) {
            return Some(id);
        }
        let mut children: Vec<SceneNodeId> = node.children.clone();
        children.reverse();
        stack.extend(children);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_api::{AudioCommandQueue, InputSnapshot, ScriptEventQueue, TimeInfo};
    use crate::view::RuntimeViewState;
    use raf_core::scene::SceneGraph;
    #[test]
    fn grab_independent_sockets_follow_pose_and_release_only_their_item() {
        let mut scene = SceneGraph::new();
        let actor = scene.add_root("Character");
        let left = scene.add_child(actor, "left_hand");
        let right = scene.add_child(actor, "right_hand");
        let cup = scene.add_root("Cup");
        let remote = scene.add_root("Remote");
        scene.get_mut(right).unwrap().rigid_body.enabled = true;
        {
            let body = &mut scene.get_mut(remote).unwrap().rigid_body;
            body.enabled = true;
            body.body_type = RigidBodyType::Dynamic;
        }
        let mut ctx = ScriptContext {
            scene: &mut scene,
            view: &mut RuntimeViewState::default(),
            input: &InputSnapshot::default(),
            audio: &mut AudioCommandQueue::default(),
            events: &mut ScriptEventQueue::default(),
            time: TimeInfo::default(),
            instance_id: 1,
            owner: None,
            behavior_source: None,
            entity_limit: 100,
            cancellation: None,
            deadline: None,
            navigation: None,
        };
        let [owner, a, b] = [actor, cup, remote].map(|id| NodeHandle::scoped(id, &ctx));
        ctx.grab_attach(owner, "left_hand", a).unwrap();
        assert!(ctx.grab_attach(owner, "left_hand", b).is_err());
        assert_eq!(ctx.scene.get(remote).unwrap().parent, None);
        ctx.grab_attach(owner, "right_hand", b).unwrap();
        assert!(ctx.scene.get(remote).unwrap().physics_joints[0].is_valid());
        ctx.scene.get_mut(left).unwrap().position = Vec3::Y;
        assert_eq!(ctx.scene.world_matrix(cup).w_axis.truncate(), Vec3::Y);
        ctx.grab_release(a).unwrap();
        assert!(ctx.grab_release(a).is_err());
        assert_eq!(ctx.held_item(owner).unwrap(), Some(b));
        assert_eq!(ctx.scene.get(remote).unwrap().parent, Some(right));
        assert_eq!(ctx.scene.get(cup).unwrap().position, Vec3::Y);
        assert!(ctx
            .grab_throw(b, Vec3::splat(f32::NAN), Vec3::ZERO)
            .is_err());
        assert_eq!(ctx.scene.get(remote).unwrap().parent, Some(right));
        ctx.grab_throw(b, Vec3::new(2.0, 3.0, 4.0), Vec3::Y)
            .unwrap();
        assert!(ctx.scene.get(remote).unwrap().physics_joints.is_empty());
        assert_eq!(
            ctx.scene.get(remote).unwrap().rigid_body.velocity,
            Vec3::new(2.0, 3.0, 4.0)
        );
        assert_eq!(
            ctx.scene.get(remote).unwrap().rigid_body.angular_velocity,
            Vec3::Y
        );
        assert_eq!(ctx.held_item(owner).unwrap(), None);
    }
}
