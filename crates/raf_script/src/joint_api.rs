//! Host operations for collision filters and authored constraints.
use crate::{NodeHandle, ScriptContext, ScriptError, ScriptResult};
use glam::Vec3;
use raf_core::scene::joint::{JointKind, JointMotor, PhysicsJoint, MAX_JOINTS_PER_BODY};

const JOINTS_PER_ENTITY: usize = MAX_JOINTS_PER_BODY;

fn invalid(message: &str) -> ScriptError {
    ScriptError::InvalidArgument(message.into())
}

/// Stable slug used by scripts and the inspector. Accepts every authored kind,
/// including the extended solver kinds.
pub fn joint_kind_from_slug(slug: &str) -> Option<JointKind> {
    JointKind::ALL
        .into_iter()
        .find(|kind| kind.slug().eq_ignore_ascii_case(slug.trim()))
}

impl NodeHandle {
    pub fn attach_collider_to_parent(
        &self,
        ctx: &mut ScriptContext<'_>,
        attached: bool,
    ) -> ScriptResult<()> {
        let id = self.resolve(ctx)?;
        let node = ctx
            .scene
            .get(id)
            .ok_or_else(|| invalid("Collider was deleted"))?;
        let owner = if attached {
            if node.rigid_body.enabled {
                return Err(invalid(
                    "A compound collider cannot have its own active body",
                ));
            }
            let parent = node
                .parent
                .and_then(|id| ctx.scene.get(id))
                .filter(|node| node.rigid_body.enabled)
                .ok_or_else(|| invalid("An enabled direct parent body is required"))?;
            Some(parent.uuid)
        } else {
            None
        };
        ctx.scene
            .get_mut(id)
            .ok_or_else(|| invalid("Collider was deleted"))?
            .collider
            .body_owner = owner;
        Ok(())
    }
    pub fn set_collision_filter(
        &self,
        ctx: &mut ScriptContext<'_>,
        layer: u32,
        mask: u32,
    ) -> ScriptResult<()> {
        let id = self.resolve(ctx)?;
        let collider = &mut ctx
            .scene
            .get_mut(id)
            .ok_or_else(|| invalid("Collider was deleted"))?
            .collider;
        collider.collision_layer = layer;
        collider.collision_mask = mask;
        Ok(())
    }

    pub fn add_physics_joint(
        &self,
        ctx: &mut ScriptContext<'_>,
        target: NodeHandle,
        kind: JointKind,
        anchors: [Vec3; 2],
        axes: [Vec3; 2],
    ) -> ScriptResult<usize> {
        let id = self.resolve(ctx)?;
        let target_id = target.resolve(ctx)?;
        if id == target_id {
            return Err(invalid("Cannot constrain an entity to itself"));
        }
        let target = ctx
            .scene
            .get(target_id)
            .ok_or_else(|| invalid("Joint target was deleted"))?
            .uuid;
        let mut joint = PhysicsJoint::new(target, kind, anchors[0], anchors[1]);
        joint.local_axis = axes[0];
        joint.target_axis = axes[1];
        if !joint.is_valid() {
            return Err(invalid("Invalid physics joint anchors or axes"));
        }
        let joints = &mut ctx
            .scene
            .get_mut(id)
            .ok_or_else(|| invalid("Joint owner was deleted"))?
            .physics_joints;
        if joints.len() >= JOINTS_PER_ENTITY {
            return Err(invalid("Joint count limit exceeded"));
        }
        let index = joints.len();
        joints.push(joint);
        Ok(index)
    }

    /// Remove the joint at `index` and return it. Later joints shift down
    /// by one position; callers holding indices must re-read them. The
    /// runtime solvers rebuild their rows from the scene each tick, so a
    /// removed joint simply stops being solved.
    pub fn remove_physics_joint(
        &self,
        ctx: &mut ScriptContext<'_>,
        index: usize,
    ) -> ScriptResult<PhysicsJoint> {
        let id = self.resolve(ctx)?;
        let joints = &mut ctx
            .scene
            .get_mut(id)
            .ok_or_else(|| invalid("Joint owner was deleted"))?
            .physics_joints;
        if index >= joints.len() {
            return Err(invalid("Invalid joint index"));
        }
        Ok(joints.remove(index))
    }

    pub fn configure_joint_motion(
        &self,
        ctx: &mut ScriptContext<'_>,
        index: usize,
        limits: Option<[f32; 2]>,
        motor: Option<JointMotor>,
        break_impulse: Option<f32>,
    ) -> ScriptResult<()> {
        self.edit_joint(ctx, index, |joint| {
            joint.limits = limits;
            joint.motor = motor;
            joint.break_impulse = break_impulse;
        })
    }

    pub fn configure_joint_spring(
        &self,
        ctx: &mut ScriptContext<'_>,
        index: usize,
        rest_length: f32,
        stiffness: f32,
        damping: f32,
    ) -> ScriptResult<()> {
        self.edit_joint(ctx, index, |joint| {
            joint.rest_length = rest_length;
            joint.stiffness = stiffness;
            joint.damping = damping;
        })
    }

    /// Extended settings for the newer solver kinds. `None` clears the field;
    /// `motor_target` is radians for a motor, `twist_limits` radians for a
    /// cone-twist and `break_force` N/N m for a breakable link.
    pub fn configure_joint_extended(
        &self,
        ctx: &mut ScriptContext<'_>,
        index: usize,
        motor_target: Option<f32>,
        twist_limits: Option<[f32; 2]>,
        break_force: Option<f32>,
    ) -> ScriptResult<()> {
        if motor_target.is_some_and(|value| !value.is_finite()) {
            return Err(invalid("Joint motor target must be finite"));
        }
        if let Some([min, max]) = twist_limits {
            if !min.is_finite() || !max.is_finite() || min > max {
                return Err(invalid("Joint twist limits must be finite and ordered"));
            }
        }
        if break_force.is_some_and(|value| !value.is_finite() || value <= 0.0) {
            return Err(invalid("Joint break force must be finite and positive"));
        }
        self.edit_joint(ctx, index, |joint| {
            joint.motor_target = motor_target;
            joint.twist_limits = twist_limits;
            joint.break_force = break_force;
        })
    }

    fn edit_joint(
        &self,
        ctx: &mut ScriptContext<'_>,
        index: usize,
        mutate: impl FnOnce(&mut PhysicsJoint),
    ) -> ScriptResult<()> {
        let id = self.resolve(ctx)?;
        let joint = ctx
            .scene
            .get_mut(id)
            .and_then(|node| node.physics_joints.get_mut(index))
            .ok_or_else(|| invalid("Invalid joint index"))?;
        let mut candidate = joint.clone();
        mutate(&mut candidate);
        if !candidate.is_valid() {
            return Err(invalid("Invalid joint settings"));
        }
        *joint = candidate;
        Ok(())
    }
}
