//! Script goals are resolved once per fixed tick by the contact solver.
//! Writing transforms here would bypass the obstacle sweep and apply weights twice.

use crate::{NodeHandle, ScriptContext, ScriptError, ScriptResult};
use glam::Vec3;
use raf_core::scene::animation::{resolve_path, IkOverride, IkTarget};
use raf_core::scene::SceneNodeId;

fn invalid(message: &str) -> ScriptError {
    ScriptError::InvalidArgument(message.into())
}

impl ScriptContext<'_> {
    /// Point one authored contact chain at `target`.
    ///
    /// `chain` selects the contact: empty or `"0"` for the first, an index
    /// number, or the root joint name of a chain. Exactly one of
    /// `target_entity` / `target_position` must be set. `weight` blends
    /// between the current tip and the goal; zero clears the dynamic goal
    /// and restores purely authored contact behaviour.
    pub fn set_ik_goal(
        &mut self,
        handle: NodeHandle,
        chain: &str,
        target_entity: Option<NodeHandle>,
        target_position: Option<Vec3>,
        weight: f32,
    ) -> ScriptResult<()> {
        if !weight.is_finite() {
            return Err(invalid("IK weight must be finite"));
        }
        if target_entity.is_some() == target_position.is_some() {
            return Err(invalid(
                "IK goal requires exactly one target: entity or position",
            ));
        }
        let owner_id = handle.resolve(self)?;
        let root_id = self.resolve_contact(owner_id, chain)?;
        let root = self
            .scene
            .get(root_id)
            .ok_or_else(|| invalid("IK root was removed"))?
            .uuid;
        let target = match (target_entity, target_position) {
            (Some(entity), None) => {
                let id = entity.resolve(self)?;
                let uuid = self
                    .scene
                    .get(id)
                    .ok_or(ScriptError::InvalidHandle(entity.raw()))?
                    .uuid;
                IkTarget::Entity(id, uuid)
            }
            (None, Some(position)) if position.is_finite() => IkTarget::Position(position),
            _ => return Err(invalid("IK target position must be finite")),
        };
        let node = self
            .scene
            .get_mut(owner_id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?;
        node.ik_overrides.retain(|entry| entry.root != root);
        if weight > 0.0 {
            node.ik_overrides.push(IkOverride {
                root,
                target,
                weight: weight.min(1.0),
            });
        }
        Ok(())
    }

    /// Clear all dynamic goals and restore the authored contacts.
    pub fn clear_ik_goal(&mut self, handle: NodeHandle) -> ScriptResult<()> {
        let owner_id = handle.resolve(self)?;
        self.scene
            .get_mut(owner_id)
            .ok_or(ScriptError::InvalidHandle(handle.raw()))?
            .ik_overrides
            .clear();
        Ok(())
    }

    fn resolve_contact(&self, owner_id: SceneNodeId, chain: &str) -> ScriptResult<SceneNodeId> {
        let node = self
            .scene
            .get(owner_id)
            .ok_or_else(|| invalid("IK owner was deleted"))?;
        let rig = node
            .animation
            .as_ref()
            .ok_or_else(|| invalid("Entity has no animation rig for IK"))?;
        if rig.contacts.is_empty() {
            return Err(invalid("Animation rig declares no IK contact chains"));
        }
        let wanted = chain.trim();
        let index = if wanted.is_empty() {
            Some(0)
        } else if let Ok(parsed) = wanted.parse::<usize>() {
            Some(parsed)
        } else {
            let mut matches = rig
                .contacts
                .iter()
                .enumerate()
                .filter_map(|(index, contact)| {
                    let root = self
                        .scene
                        .get(resolve_path(self.scene, owner_id, contact.chain.first()?).ok()?)?;
                    (root.name == wanted).then_some(index)
                });
            let first = matches.next();
            if matches.next().is_some() {
                return Err(invalid("Ambiguous IK root name, use the chain index"));
            }
            first
        };
        let index = index
            .filter(|index| *index < rig.contacts.len())
            .ok_or_else(|| invalid("IK chain was not found on the rig"))?;
        resolve_path(
            self.scene,
            owner_id,
            rig.contacts[index]
                .chain
                .first()
                .ok_or_else(|| invalid("Empty IK chain"))?,
        )
        .map_err(|error| invalid(&error))
    }
}
