//! Thin Rhai adapter; validation and mutations belong to physics_api.
use super::rhai_backend::{with_ctx, RhaiResult};
use super::rhai_scene_api::{array, vector};
use crate::{NodeHandle, ScriptError};
use raf_core::scene::RigidBodyType;
use rhai::{Array, Dynamic, Engine, ImmutableString, INT};

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn("get_wind_at", |position: Array| -> RhaiResult<Array> {
        with_ctx(|ctx| Ok(array(ctx.get_wind_at(vector(position)?)?.to_array())))
    });
    engine.register_fn("set_wind_direction", |direction: Array| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.set_wind_direction(vector(direction)?))
    });
    engine.register_fn("set_wind_speed", |speed_mps: f64| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.set_wind_speed(speed_mps as f32))
    });
    engine.register_fn(
        "set_wind_response",
        |body: &mut NodeHandle, area_m2: f64| -> RhaiResult<()> {
            with_ctx(|ctx| body.set_wind_response(ctx, area_m2 as f32))
        },
    );
    super::rhai_joint_api::register(engine);
    super::rhai_vehicle_api::register(engine);
    engine.register_fn(
        "configure_character",
        |h: &mut NodeHandle, radius: f64, height: f64| -> RhaiResult<()> {
            with_ctx(|ctx| {
                let defaults = raf_core::runtime_config::ProjectRuntimeSettings::default();
                let [jump, _, slope] = ctx.view.character_defaults.unwrap_or([
                    defaults.character_jump_height,
                    defaults.character_speed,
                    defaults.character_max_slope_degrees,
                ]);
                h.configure_character(
                    ctx,
                    radius as f32,
                    height as f32,
                    slope,
                    raf_core::scene::CharacterController::default().max_step_height,
                    jump,
                )
            })
        },
    );
    engine.register_fn(
        "character_move",
        |h: &mut NodeHandle, direction: Array| -> RhaiResult<()> {
            with_ctx(|ctx| {
                let speed = ctx
                    .view
                    .character_defaults
                    .map(|values| values[1])
                    .unwrap_or_else(|| {
                        raf_core::runtime_config::ProjectRuntimeSettings::default().character_speed
                    });
                h.character_set_velocity(ctx, vector(direction)?.clamp_length_max(1.0) * speed)
            })
        },
    );
    engine.register_fn(
        "apply_force",
        |h: &mut NodeHandle, force: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.apply_force(ctx, vector(force)?))
        },
    );
    engine.register_fn(
        "apply_torque",
        |h: &mut NodeHandle, torque: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.apply_torque(ctx, vector(torque)?))
        },
    );
    engine.register_fn(
        "apply_impulse_at",
        |h: &mut NodeHandle, impulse: Array, point: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.apply_impulse_at(ctx, vector(impulse)?, vector(point)?))
        },
    );
    engine.register_fn(
        "configure_character",
        |h: &mut NodeHandle,
         radius: f64,
         height: f64,
         slope: f64,
         step: f64,
         jump: f64|
         -> RhaiResult<()> {
            with_ctx(|ctx| {
                h.configure_character(
                    ctx,
                    radius as f32,
                    height as f32,
                    slope as f32,
                    step as f32,
                    jump as f32,
                )
            })
        },
    );
    engine.register_fn(
        "character_set_velocity",
        |h: &mut NodeHandle, v: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.character_set_velocity(ctx, vector(v)?))
        },
    );
    engine.register_fn("character_jump", |h: &mut NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| h.character_jump(ctx))
    });
    engine.register_fn("character_grounded", |h: NodeHandle| -> RhaiResult<bool> {
        with_ctx(|ctx| h.character_grounded(ctx))
    });
    engine.register_fn("set_world_gravity", |v: Array| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.set_world_gravity(vector(v)?))
    });
    engine.register_fn(
        "set_character_body",
        |h: &mut NodeHandle, enabled: bool| -> RhaiResult<()> {
            with_ctx(|ctx| h.set_character_body(ctx, enabled))
        },
    );
    engine.register_fn("get_velocity", |h: NodeHandle| -> RhaiResult<Array> {
        with_ctx(|ctx| Ok(array(h.velocity(ctx)?.to_array())))
    });
    engine.register_fn(
        "set_velocity",
        |h: &mut NodeHandle, v: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.set_velocity(ctx, vector(v)?))
        },
    );
    engine.register_fn(
        "add_velocity",
        |h: &mut NodeHandle, v: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.add_velocity(ctx, vector(v)?))
        },
    );
    engine.register_fn(
        "apply_impulse",
        |h: &mut NodeHandle, v: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.apply_impulse(ctx, vector(v)?))
        },
    );
    engine.register_fn(
        "configure_body",
        |h: &mut NodeHandle,
         kind: ImmutableString,
         gravity: bool,
         trigger: bool,
         mass: f64,
         damping: f64|
         -> RhaiResult<()> {
            with_ctx(|ctx| {
                let kind = match kind.as_str() {
                    "static" => RigidBodyType::Static,
                    "dynamic" => RigidBodyType::Dynamic,
                    "kinematic" => RigidBodyType::Kinematic,
                    _ => {
                        return Err(ScriptError::InvalidArgument(
                            "Body type must be static, dynamic or kinematic".into(),
                        ))
                    }
                };
                h.configure_body(ctx, kind, gravity, trigger, mass as f32, damping as f32)
            })
        },
    );
    engine.register_fn(
        "set_physics_enabled",
        |h: &mut NodeHandle, enabled: bool| -> RhaiResult<()> {
            with_ctx(|ctx| h.set_physics_enabled(ctx, enabled))
        },
    );
    engine.register_fn(
        "set_aabb_collider",
        |h: &mut NodeHandle, min: Array, max: Array| -> RhaiResult<()> {
            with_ctx(|ctx| h.set_aabb_collider(ctx, vector(min)?, vector(max)?))
        },
    );
    engine.register_fn(
        "make_grabbable",
        |h: &mut NodeHandle, half_extents: Array, mass: f64, damping: f64| -> RhaiResult<()> {
            with_ctx(|ctx| {
                h.make_grabbable(ctx, vector(half_extents)?, mass as f32, damping as f32)
            })
        },
    );
    engine.register_fn(
        "set_ik_goal",
        |handle: NodeHandle, chain: Dynamic, target: Dynamic, weight: f64| -> RhaiResult<()> {
            let chain = if chain.is_unit() {
                String::new()
            } else if chain.is::<INT>() {
                chain.cast::<INT>().to_string()
            } else if chain.is::<ImmutableString>() {
                chain.cast::<ImmutableString>().to_string()
            } else {
                return Err("IK chain must be an index, a chain name or ()".into());
            };
            if target.is::<NodeHandle>() {
                let entity = target.cast::<NodeHandle>();
                with_ctx(|ctx| ctx.set_ik_goal(handle, &chain, Some(entity), None, weight as f32))
            } else if target.is::<Array>() {
                let position = target.cast::<Array>();
                with_ctx(|ctx| {
                    ctx.set_ik_goal(handle, &chain, None, Some(vector(position)?), weight as f32)
                })
            } else {
                Err("IK target must be an entity handle or [x, y, z]".into())
            }
        },
    );
    engine.register_fn("clear_ik_goal", |handle: NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| ctx.clear_ik_goal(handle))
    });
    engine.register_fn(
        "clear_ik_goal",
        |handle: NodeHandle, chain: Dynamic| -> RhaiResult<()> {
            let chain = if chain.is::<INT>() {
                chain.cast::<INT>().to_string()
            } else if chain.is::<ImmutableString>() {
                chain.cast::<ImmutableString>().to_string()
            } else {
                return Err("IK chain must be an index or a chain name".into());
            };
            with_ctx(|ctx| ctx.clear_ik_goal_chain(handle, &chain))
        },
    );
    engine.register_fn("remove_collider", |h: &mut NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| h.remove_collider(ctx))
    });
}

#[cfg(test)]
mod tests {
    use crate::backends::rhai_backend::{call_on_start, compile_source, create_engine};
    use crate::host_api::{
        AudioCommandQueue, InputSnapshot, ScriptContext, ScriptEventQueue, TimeInfo,
    };
    use crate::view::RuntimeViewState;
    use glam::Vec3;
    use raf_core::scene::animation::{AnimationRig, ContactGoal, PoseContact};
    use raf_core::scene::{ColliderType, RigidBodyType, SceneGraph};

    fn run_script(scene: &mut SceneGraph, source: &str) -> (bool, Vec<String>) {
        let engine = create_engine(100_000);
        let script =
            compile_source(&engine, "physics_ik.rhai", source).expect("Rhai source should compile");
        let mut view = RuntimeViewState::default();
        let input = InputSnapshot::default();
        let mut audio = AudioCommandQueue::default();
        let mut events = ScriptEventQueue::default();
        let mut ctx = ScriptContext {
            scene,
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
        let result = call_on_start(&engine, &script, &mut ctx);
        (result.success, result.errors)
    }

    fn contact(path: &str) -> PoseContact {
        PoseContact {
            chain: vec![vec![path.to_owned()]],
            goal: ContactGoal::Ground {
                above: 1.0,
                below: 1.0,
                minimum_alignment: 0.0,
            },
            pole: Vec3::Y,
            radius: 0.05,
            weight: 1.0,
        }
    }

    #[test]
    fn make_grabbable_rhai_execution_is_atomic_and_configures_body() {
        let mut scene = SceneGraph::new();
        let package_id = scene.add_root("Package");
        {
            let package = scene.get_mut(package_id).unwrap();
            package.collider.collider_type = ColliderType::ConvexHull;
            package.collider.aabb.min = Vec3::splat(-2.0);
            package.collider.aabb.max = Vec3::splat(2.0);
            package.collider.offset = Vec3::new(0.0, 1.0, 0.0);
            package.rigid_body.enabled = false;
            package.rigid_body.body_type = RigidBodyType::Static;
            package.rigid_body.use_gravity = false;
            package.rigid_body.is_trigger = true;
            package.rigid_body.is_character = true;
            package.rigid_body.mass = 7.0;
            package.rigid_body.damping = 0.8;
        }

        let (success, errors) = run_script(
            &mut scene,
            r#"
            fn on_start() {
                let pickup_item = get_node("Package");
                make_grabbable(pickup_item, [0.2, 0.0, 0.1], 1.0, 0.1);
            }
            "#,
        );

        assert!(!success, "zero half-extent should fail Rhai execution");
        assert!(!errors.is_empty());
        let package = scene.get(package_id).unwrap();
        assert_eq!(package.collider.collider_type, ColliderType::ConvexHull);
        assert_eq!(package.collider.aabb.min, Vec3::splat(-2.0));
        assert_eq!(package.collider.aabb.max, Vec3::splat(2.0));
        assert_eq!(package.collider.offset, Vec3::new(0.0, 1.0, 0.0));
        assert!(!package.rigid_body.enabled);
        assert_eq!(package.rigid_body.body_type, RigidBodyType::Static);
        assert!(!package.rigid_body.use_gravity);
        assert!(package.rigid_body.is_trigger);
        assert!(package.rigid_body.is_character);
        assert_eq!(package.rigid_body.mass, 7.0);
        assert_eq!(package.rigid_body.damping, 0.8);

        let (success, errors) = run_script(
            &mut scene,
            r#"
            fn on_start() {
                let pickup_item = get_node("Package");
                make_grabbable(pickup_item, [0.2, 0.15, 0.1], 1.5, 0.1);
            }
            "#,
        );

        assert!(success, "Rhai execution failed: {errors:?}");
        let package = scene.get(package_id).unwrap();
        assert_eq!(package.collider.collider_type, ColliderType::Aabb);
        assert_eq!(package.collider.aabb.min, Vec3::new(-0.2, -0.15, -0.1));
        assert_eq!(package.collider.aabb.max, Vec3::new(0.2, 0.15, 0.1));
        assert_eq!(package.collider.offset, Vec3::ZERO);
        assert!(package.rigid_body.enabled);
        assert_eq!(package.rigid_body.body_type, RigidBodyType::Dynamic);
        assert!(package.rigid_body.use_gravity);
        assert!(!package.rigid_body.is_trigger);
        assert!(!package.rigid_body.is_character);
        assert_eq!(package.rigid_body.mass, 1.5);
        assert_eq!(package.rigid_body.damping, 0.1);
    }

    #[test]
    fn selective_ik_goal_clear_executes_in_rhai_and_preserves_other_chains() {
        let mut scene = SceneGraph::new();
        let rig_id = scene.add_root("Rig");
        let left_arm = scene.add_child(rig_id, "LeftArm");
        let right_arm = scene.add_child(rig_id, "RightArm");
        let left_leg = scene.add_child(rig_id, "LeftLeg");
        let target_id = scene.add_root("Target");
        scene.get_mut(rig_id).unwrap().animation = Some(AnimationRig {
            layers: Vec::new(),
            impact: None,
            contacts: vec![contact("LeftArm"), contact("RightArm"), contact("LeftLeg")],
            motion_match: None,
            physics_follow: Vec::new(),
        });

        let (success, errors) = run_script(
            &mut scene,
            r#"
            fn on_start() {
                let rig = get_node("Rig");
                let target = get_node("Target");
                set_ik_goal(rig, "LeftArm", target, 1.0);
                set_ik_goal(rig, "RightArm", target, 0.75);
                set_ik_goal(rig, "LeftLeg", target, 0.5);
            }
            "#,
        );
        assert!(success, "Rhai execution failed: {errors:?}");
        assert_eq!(scene.get(rig_id).unwrap().ik_overrides.len(), 3);

        let (success, errors) = run_script(
            &mut scene,
            r#"
            fn on_start() {
                clear_ik_goal(get_node("Rig"), "MissingChain");
            }
            "#,
        );
        assert!(!success, "unknown chain should fail Rhai execution");
        assert!(!errors.is_empty());
        assert_eq!(scene.get(rig_id).unwrap().ik_overrides.len(), 3);

        let (success, errors) = run_script(
            &mut scene,
            r#"
            fn on_start() {
                let rig = get_node("Rig");
                clear_ik_goal(rig, "LeftArm");
                clear_ik_goal(rig, 2);
            }
            "#,
        );
        assert!(success, "Rhai execution failed: {errors:?}");
        let overrides = &scene.get(rig_id).unwrap().ik_overrides;
        assert_eq!(overrides.len(), 1);
        assert_eq!(overrides[0].root, scene.get(right_arm).unwrap().uuid);
        assert_ne!(overrides[0].root, scene.get(left_arm).unwrap().uuid);
        assert_ne!(overrides[0].root, scene.get(left_leg).unwrap().uuid);
        assert_eq!(overrides[0].weight, 0.75);

        let (success, errors) = run_script(
            &mut scene,
            r#"
            fn on_start() {
                clear_ik_goal(get_node("Rig"));
            }
            "#,
        );
        assert!(success, "Rhai execution failed: {errors:?}");
        assert!(scene.get(rig_id).unwrap().ik_overrides.is_empty());
        assert!(scene.get(target_id).is_some());
    }
}
