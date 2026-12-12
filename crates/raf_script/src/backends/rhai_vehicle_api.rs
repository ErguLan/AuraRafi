//! Thin Rhai adapter for wheeled-body controls and telemetry.
use super::rhai_backend::{with_ctx, RhaiResult};
use crate::NodeHandle;
use raf_core::scene::vehicle::VehicleControls;
use rhai::{Array, Dynamic, Engine, Map};

fn invalid(message: &str) -> Box<rhai::EvalAltResult> {
    message.to_owned().into()
}

fn controls(throttle: f64, brake: f64, handbrake: f64, steer: f64) -> VehicleControls {
    VehicleControls {
        throttle: throttle as f32,
        brake: brake as f32,
        handbrake: handbrake as f32,
        steer: steer as f32,
    }
}

fn state_map(telemetry: &raf_core::scene::vehicle::VehicleTelemetry) -> Map {
    let mut map = Map::new();
    map.insert("body".into(), Dynamic::from(telemetry.body.to_string()));
    map.insert("mass".into(), Dynamic::from(telemetry.mass as f64));
    map.insert("valid".into(), Dynamic::from(telemetry.valid));
    map.insert(
        "issue".into(),
        match telemetry.issue {
            Some(issue) => Dynamic::from(issue.slug()),
            None => Dynamic::UNIT,
        },
    );
    map.insert(
        "wheel_count".into(),
        Dynamic::from(telemetry.wheel_count as i64),
    );
    map.insert("speed".into(), Dynamic::from(telemetry.speed as f64));
    map.insert(
        "forward_speed".into(),
        Dynamic::from(telemetry.forward_speed as f64),
    );
    map.insert("rpm".into(), Dynamic::from(telemetry.engine_rpm as f64));
    map.insert("gear".into(), Dynamic::from(telemetry.gear as i64));
    map.insert("steering".into(), Dynamic::from(telemetry.steering as f64));
    map.insert(
        "wheel_compression".into(),
        telemetry
            .wheel_compression
            .iter()
            .map(|value| Dynamic::from(*value as f64))
            .collect::<Array>()
            .into(),
    );
    map.insert(
        "wheel_contact".into(),
        telemetry
            .wheel_contact
            .iter()
            .map(|value| Dynamic::from(*value))
            .collect::<Array>()
            .into(),
    );
    map.insert(
        "wheel_angular_velocity".into(),
        telemetry
            .wheel_angular_velocity
            .iter()
            .map(|value| Dynamic::from(*value as f64))
            .collect::<Array>()
            .into(),
    );
    map.insert(
        "suspension_force".into(),
        telemetry
            .suspension_force
            .iter()
            .map(|value| Dynamic::from(*value as f64))
            .collect::<Array>()
            .into(),
    );
    map
}

pub(super) fn register(engine: &mut Engine) {
    engine.register_fn(
        "set_vehicle_controls",
        |h: &mut NodeHandle,
         throttle: f64,
         brake: f64,
         handbrake: f64,
         steer: f64|
         -> RhaiResult<()> {
            let controls = controls(throttle, brake, handbrake, steer);
            if let Err(error) = controls.validate() {
                return Err(invalid(error));
            }
            with_ctx(|ctx| h.set_vehicle_controls(ctx, controls))
        },
    );
    engine.register_fn(
        "clear_vehicle_controls",
        |h: &mut NodeHandle| -> RhaiResult<()> { with_ctx(|ctx| h.clear_vehicle_controls(ctx)) },
    );
    engine.register_fn("reset_vehicle", |h: &mut NodeHandle| -> RhaiResult<()> {
        with_ctx(|ctx| h.reset_vehicle(ctx))
    });
    engine.register_fn("vehicle_state", |h: &mut NodeHandle| -> RhaiResult<Map> {
        with_ctx(|ctx| {
            h.vehicle_telemetry(ctx)
                .map(|telemetry| state_map(&telemetry))
        })
    });
    engine.register_fn(
        "vehicle_body_uuid",
        |h: &mut NodeHandle| -> RhaiResult<String> {
            with_ctx(|ctx| {
                h.vehicle_telemetry(ctx)
                    .map(|telemetry| telemetry.body.to_string())
            })
        },
    );
}

#[cfg(test)]
mod vehicle_script_tests {
    use crate::backends::rhai_backend::{call_on_start, compile_source, create_engine};
    use crate::host_api::{
        AudioCommandQueue, InputSnapshot, ScriptContext, ScriptEventQueue, TimeInfo,
    };
    use crate::view::RuntimeViewState;
    use raf_core::scene::vehicle::{VehicleState, VehicleTelemetry};
    use raf_core::scene::{Primitive, RigidBodyType, SceneGraph, VariableValue};
    use uuid::Uuid;

    fn vehicle_scene() -> (SceneGraph, Uuid) {
        let mut scene = SceneGraph::new();
        let car = scene.add_root_with_primitive("Car", Primitive::Cube);
        scene.add_root_with_primitive("Plain", Primitive::Cube);
        let node = scene.get_mut(car).unwrap();
        node.rigid_body.enabled = true;
        node.rigid_body.body_type = RigidBodyType::Dynamic;
        node.rigid_body.mass = 1_250.0;
        node.vehicle = Some(raf_core::scene::joint::VehicleConfig::default());
        let uuid = node.uuid;
        (scene, uuid)
    }

    fn run_script(
        source: &str,
        seed: Option<VehicleTelemetry>,
    ) -> (SceneGraph, RuntimeViewState, Vec<String>) {
        let engine = create_engine(100_000);
        let script =
            compile_source(&engine, "vehicle.rhai", source).expect("vehicle script compiles");
        let (mut scene, uuid) = vehicle_scene();
        let mut view = RuntimeViewState::default();
        if let Some(telemetry) = seed {
            view.vehicle.telemetry.insert(uuid, telemetry);
        }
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
        (scene, view, errors)
    }

    #[test]
    fn vehicle_script_stages_controls_and_reads_telemetry() {
        let telemetry = VehicleTelemetry::from_state(
            Uuid::nil(),
            1_250.0,
            &VehicleState {
                wheel_count: 4,
                steering: -0.25,
                gear: 2,
                engine_rpm: 3_200.0,
                speed: 12.5,
                forward_speed: 12.0,
                wheel_compression: [0.1, 0.2, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                wheel_grounded: [true, true, false, false, false, false, false, false],
                ..VehicleState::default()
            },
        );
        let (scene, view, errors) = run_script(
            r#"
            fn on_start() {
                let car = get_node("Car");
                set_vehicle_controls(car, 1.0, 0.0, 0.0, -0.25);
                let state = vehicle_state(car);
                car.set_property("speed", state.speed);
                car.set_property("rpm", state.rpm);
                car.set_property("gear", state.gear);
                car.set_property("compression", state.wheel_compression[1]);
                car.set_property("contact", state.wheel_contact[0]);
                car.set_property("airborne", state.wheel_contact[2]);
            }
            "#,
            Some(telemetry),
        );
        assert!(errors.is_empty(), "{errors:?}");
        let node = scene.iter().find(|(_, node)| node.name == "Car").unwrap().1;
        assert_eq!(
            node.get_variable("speed"),
            Some(&VariableValue::Number(12.5))
        );
        assert_eq!(
            node.get_variable("rpm"),
            Some(&VariableValue::Number(3_200.0))
        );
        assert_eq!(node.get_variable("gear"), Some(&VariableValue::Number(2.0)));
        assert_eq!(
            node.get_variable("compression"),
            Some(&VariableValue::Number(0.2))
        );
        assert_eq!(
            node.get_variable("contact"),
            Some(&VariableValue::Bool(true))
        );
        assert_eq!(
            node.get_variable("airborne"),
            Some(&VariableValue::Bool(false))
        );
        let uuid = node.uuid;
        let staged = view.vehicle.controls.get(&uuid).expect("controls staged");
        assert_eq!(staged.throttle, 1.0);
        assert_eq!(staged.steer, -0.25);
        assert!(view.vehicle.resets.is_empty());
    }

    #[test]
    fn vehicle_script_rejects_invalid_entities_and_control_ranges() {
        let (_, _, errors) = run_script(
            r#"
            fn on_start() {
                let plain = get_node("Plain");
                set_vehicle_controls(plain, 1.0, 0.0, 0.0, 0.0);
            }
            "#,
            None,
        );
        assert!(
            errors
                .iter()
                .any(|error| error.contains("vehicle component")),
            "{errors:?}"
        );

        let (_, view, errors) = run_script(
            r#"
            fn on_start() {
                let car = get_node("Car");
                set_vehicle_controls(car, 1.5, 0.0, 0.0, 0.0);
            }
            "#,
            None,
        );
        assert!(
            errors.iter().any(|error| error.contains("0..1")),
            "{errors:?}"
        );
        assert!(view.vehicle.controls.is_empty());

        let (_, view, errors) = run_script(
            r#"
            fn on_start() {
                let car = get_node("Car");
                let huge = 1e308 * 10.0;
                set_vehicle_controls(car, huge, 0.0, 0.0, 0.0);
            }
            "#,
            None,
        );
        assert!(
            errors.iter().any(|error| error.contains("finite")),
            "{errors:?}"
        );
        assert!(view.vehicle.controls.is_empty());

        let (_, view, errors) = run_script(
            r#"
            fn on_start() {
                let car = get_node("Car");
                set_vehicle_controls(car, 1.0, 0.0, 0.0, -1.5);
            }
            "#,
            None,
        );
        assert!(
            errors.iter().any(|error| error.contains("-1..1")),
            "{errors:?}"
        );
        assert!(view.vehicle.controls.is_empty());
    }

    #[test]
    fn vehicle_script_reset_clears_controls_and_queues_solver_reset() {
        let (scene, view, errors) = run_script(
            r#"
            fn on_start() {
                let car = get_node("Car");
                set_vehicle_controls(car, 0.5, 0.5, 0.0, 0.0);
                reset_vehicle(car);
            }
            "#,
            None,
        );
        assert!(errors.is_empty(), "{errors:?}");
        let uuid = scene
            .iter()
            .find(|(_, node)| node.name == "Car")
            .unwrap()
            .1
            .uuid;
        assert!(!view.vehicle.controls.contains_key(&uuid));
        assert_eq!(view.vehicle.resets, vec![uuid]);
    }
}
