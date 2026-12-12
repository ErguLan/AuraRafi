use super::rhai_backend::{with_ctx, RhaiResult};
use super::rhai_scene_api::vector;
use crate::joint_api::joint_kind_from_slug;
use crate::NodeHandle;
use raf_core::scene::joint::JointMotor;
use rhai::{Array, Dynamic, Engine, ImmutableString, INT};

fn invalid(message: &str) -> Box<rhai::EvalAltResult> {
    message.to_owned().into()
}

fn optional_number(value: Dynamic, label: &str) -> RhaiResult<Option<f32>> {
    if value.is_unit() {
        return Ok(None);
    }
    let number = if value.is::<f64>() {
        value.cast::<f64>()
    } else if value.is::<INT>() {
        value.cast::<INT>() as f64
    } else {
        return Err(invalid(&format!("{label} must be a number or ()")));
    };
    let number = number as f32;
    if !number.is_finite() {
        return Err(invalid(&format!("{label} must be finite")));
    }
    Ok(Some(number))
}

fn optional_pair(value: Dynamic, label: &str) -> RhaiResult<Option<[f32; 2]>> {
    if value.is_unit() {
        return Ok(None);
    }
    if !value.is::<Array>() {
        return Err(invalid(&format!("{label} must be [min, max] or ()")));
    }
    let values = value.cast::<Array>();
    if values.len() != 2 {
        return Err(invalid(&format!("{label} must be [min, max]")));
    }
    let mut pair = [0.0_f32; 2];
    for (index, value) in values.into_iter().enumerate() {
        let number = if value.is::<f64>() {
            value.cast::<f64>()
        } else if value.is::<INT>() {
            value.cast::<INT>() as f64
        } else {
            return Err(invalid(&format!("{label} entries must be numbers")));
        };
        let number = number as f32;
        if !number.is_finite() {
            return Err(invalid(&format!("{label} must be finite")));
        }
        pair[index] = number;
    }
    Ok(Some(pair))
}

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn(
        "attach_collider_to_parent",
        |owner: &mut NodeHandle, attached: bool| -> RhaiResult<()> {
            with_ctx(|ctx| owner.attach_collider_to_parent(ctx, attached))
        },
    );
    engine.register_fn(
        "set_collision_filter",
        |owner: &mut NodeHandle, layer: i64, mask: i64| -> RhaiResult<()> {
            let layer =
                u32::try_from(layer).map_err(|_| invalid("Invalid collision layer bits"))?;
            let mask = u32::try_from(mask).map_err(|_| invalid("Invalid collision mask bits"))?;
            with_ctx(|ctx| owner.set_collision_filter(ctx, layer, mask))
        },
    );
    engine.register_fn(
        "add_physics_joint",
        |owner: &mut NodeHandle,
         target: NodeHandle,
         kind: ImmutableString,
         a: Array,
         b: Array,
         axis_a: Array,
         axis_b: Array|
         -> RhaiResult<i64> {
            let kind = joint_kind_from_slug(kind.as_str())
                .ok_or_else(|| invalid("Unknown physical joint kind"))?;
            with_ctx(|ctx| {
                Ok(owner.add_physics_joint(
                    ctx,
                    target,
                    kind,
                    [vector(a)?, vector(b)?],
                    [vector(axis_a)?, vector(axis_b)?],
                )? as i64)
            })
        },
    );
    engine.register_fn(
        "remove_physics_joint",
        |owner: &mut NodeHandle, index: i64| -> RhaiResult<i64> {
            let index = usize::try_from(index).map_err(|_| invalid("Invalid joint index"))?;
            with_ctx(|ctx| owner.remove_physics_joint(ctx, index).map(|_| index as i64))
        },
    );
    engine.register_fn(
        "configure_joint_motion",
        |owner: &mut NodeHandle,
         index: i64,
         min: f64,
         max: f64,
         velocity: f64,
         max_force: f64,
         break_impulse: f64|
         -> RhaiResult<()> {
            let index = usize::try_from(index).map_err(|_| invalid("Invalid joint index"))?;
            if !max_force.is_finite()
                || max_force < 0.0
                || !break_impulse.is_finite()
                || break_impulse < 0.0
            {
                return Err(invalid(
                    "Joint motor force and break threshold must be finite and nonnegative",
                ));
            }
            with_ctx(|ctx| {
                owner.configure_joint_motion(
                    ctx,
                    index,
                    Some([min as f32, max as f32]),
                    (max_force > 0.0).then_some(JointMotor {
                        velocity: velocity as f32,
                        max_force: max_force as f32,
                    }),
                    (break_impulse > 0.0).then_some(break_impulse as f32),
                )
            })
        },
    );
    engine.register_fn(
        "configure_joint_spring",
        |owner: &mut NodeHandle,
         index: i64,
         rest_length: f64,
         stiffness: f64,
         damping: f64|
         -> RhaiResult<()> {
            let index = usize::try_from(index).map_err(|_| invalid("Invalid joint index"))?;
            with_ctx(|ctx| {
                owner.configure_joint_spring(
                    ctx,
                    index,
                    rest_length as f32,
                    stiffness as f32,
                    damping as f32,
                )
            })
        },
    );
    // `()` clears a field, so a script can detach the optional motor/twist/break
    // settings without recreating the joint.
    engine.register_fn(
        "configure_joint_extended",
        |owner: &mut NodeHandle,
         index: i64,
         motor_target: Dynamic,
         twist_limits: Dynamic,
         break_force: Dynamic|
         -> RhaiResult<()> {
            let index = usize::try_from(index).map_err(|_| invalid("Invalid joint index"))?;
            let motor_target = optional_number(motor_target, "Joint motor target")?;
            let twist_limits = optional_pair(twist_limits, "Joint twist limits")?;
            let break_force = optional_number(break_force, "Joint break force")?;
            with_ctx(|ctx| {
                owner.configure_joint_extended(ctx, index, motor_target, twist_limits, break_force)
            })
        },
    );
}

#[cfg(test)]
mod joint_script_tests {
    use crate::backends::rhai_backend::{call_on_start, compile_source, create_engine};
    use crate::host_api::{
        AudioCommandQueue, InputSnapshot, ScriptContext, ScriptEventQueue, TimeInfo,
    };
    use crate::view::RuntimeViewState;
    use raf_core::scene::joint::{JointKind, PhysicsJoint};
    use raf_core::scene::{Primitive, SceneGraph};

    const ANCHORS: &str = "[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]";

    fn run_script(source: &str) -> (SceneGraph, Vec<PhysicsJoint>, Vec<String>) {
        let engine = create_engine(100_000);
        let script = compile_source(&engine, "joints.rhai", source).expect("joint script compiles");
        let mut scene = SceneGraph::new();
        let owner = scene.add_root_with_primitive("Owner", Primitive::Cube);
        scene.add_root_with_primitive("Target", Primitive::Cube);
        let mut view = RuntimeViewState::default();
        let input = InputSnapshot::default();
        let mut audio = AudioCommandQueue::default();
        let mut events = ScriptEventQueue::default();
        let errors = {
            let mut ctx = ScriptContext {
                scene: &mut scene,
                view: &mut view,
                input: &input,
                audio: &mut audio,
                events: &mut events,
                time: TimeInfo::default(),
                instance_id: 1,
                owner: None,
                behavior_source: None,
                entity_limit: 100,
                cancellation: None,
                deadline: None,
                navigation: None,
            };
            call_on_start(&engine, &script, &mut ctx).errors
        };
        let joints = scene
            .get(owner)
            .map(|node| node.physics_joints.clone())
            .unwrap_or_default();
        (scene, joints, errors)
    }

    #[test]
    fn joint_script_accepts_every_authored_kind() {
        let source = format!(
            r#"
            fn on_start() {{
                let owner = get_node("Owner");
                let target = get_node("Target");
                let kinds = ["fixed", "hinge", "slider", "ball", "spring", "rope",
                             "weld", "motor", "distance", "cone_twist", "breakable"];
                for kind in kinds {{
                    add_physics_joint(owner, target, kind, {ANCHORS});
                }}
            }}
            "#
        );
        let (_, joints, errors) = run_script(&source);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(joints.len(), JointKind::ALL.len());
        for (joint, kind) in joints.iter().zip(JointKind::ALL) {
            assert_eq!(joint.kind, kind);
        }
    }

    #[test]
    fn joint_script_configures_extended_fields_and_rejects_bad_values() {
        let valid = format!(
            r#"
            fn on_start() {{
                let owner = get_node("Owner");
                let target = get_node("Target");
                let index = add_physics_joint(owner, target, "cone_twist", {ANCHORS});
                configure_joint_extended(owner, index, 0.5, [-0.25, 0.25], 150.0);
            }}
            "#
        );
        let (_, joints, errors) = run_script(&valid);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(joints[0].motor_target, Some(0.5));
        assert_eq!(joints[0].twist_limits, Some([-0.25, 0.25]));
        assert_eq!(joints[0].break_force, Some(150.0));

        let inverted = format!(
            r#"
            fn on_start() {{
                let owner = get_node("Owner");
                let target = get_node("Target");
                let index = add_physics_joint(owner, target, "cone_twist", {ANCHORS});
                configure_joint_extended(owner, index, 0.5, [0.5, -0.5], 150.0);
            }}
            "#
        );
        let (_, joints, errors) = run_script(&inverted);
        assert!(
            errors.iter().any(|error| error.contains("ordered")),
            "{errors:?}"
        );
        assert_eq!(joints[0].twist_limits, None);

        let negative = format!(
            r#"
            fn on_start() {{
                let owner = get_node("Owner");
                let target = get_node("Target");
                let index = add_physics_joint(owner, target, "breakable", {ANCHORS});
                configure_joint_extended(owner, index, (), (), -5.0);
            }}
            "#
        );
        let (_, _, errors) = run_script(&negative);
        assert!(
            errors.iter().any(|error| error.contains("positive")),
            "{errors:?}"
        );

        let infinite = format!(
            r#"
            fn on_start() {{
                let owner = get_node("Owner");
                let target = get_node("Target");
                let index = add_physics_joint(owner, target, "motor", {ANCHORS});
                let huge = 1e308 * 10.0;
                configure_joint_extended(owner, index, huge, (), ());
            }}
            "#
        );
        let (_, _, errors) = run_script(&infinite);
        assert!(
            errors.iter().any(|error| error.contains("finite")),
            "{errors:?}"
        );

        let unknown = format!(
            r#"
            fn on_start() {{
                let owner = get_node("Owner");
                let target = get_node("Target");
                add_physics_joint(owner, target, "cone", {ANCHORS});
            }}
            "#
        );
        let (_, joints, errors) = run_script(&unknown);
        assert!(
            errors.iter().any(|error| error.contains("Unknown")),
            "{errors:?}"
        );
        assert!(joints.is_empty());
    }
}
