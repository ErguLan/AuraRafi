use glam::Vec3;
use raf_core::environment::MAX_WIND_AREA_M2;
use raf_core::scene::{RigidBodyType, SceneGraph, SceneNodeId};

// At sea level, in kg/m³. Effective area already includes the drag coefficient.
const AIR_DENSITY: f32 = 1.225;

pub(crate) fn step(scene: &mut SceneGraph, seconds: f64, dt: f32) {
    let wind = scene.environment().wind;
    if !wind.enabled || !wind.affects_physics {
        return;
    }
    for index in 0..scene.len() {
        let id = SceneNodeId(index);
        if !scene.is_valid_node(id) {
            continue;
        }
        let Some(node) = scene.get(id) else {
            continue;
        };
        let body = &node.rigid_body;
        if !body.enabled
            || body.body_type != RigidBodyType::Dynamic
            || body.is_trigger
            || !(0.0..=MAX_WIND_AREA_M2).contains(&body.wind_area_m2)
            || body.wind_area_m2 == 0.0
            || !body.mass.is_finite()
            || body.mass <= 0.0
        {
            continue;
        }
        let position = scene.world_matrix(id).transform_point3(Vec3::ZERO);
        let relative = wind.velocity_at(position, seconds) - body.velocity;
        // F = ½ρ A |v_rel| v_rel. Limit the single-tick impulse to the speed
        // difference so tiny bodies converge without oscillating past the air.
        let response =
            (0.5 * AIR_DENSITY * body.wind_area_m2 * relative.length() * dt / body.mass).min(1.0);
        let mut delta = relative * response;
        for (axis, locked) in body.translation_locks.iter().enumerate() {
            if *locked {
                delta[axis] = 0.0;
            }
        }
        if delta.is_finite() && delta != Vec3::ZERO {
            if let Some(node) = scene.get_mut(id) {
                node.rigid_body.velocity += delta;
                node.rigid_body.sleeping = false;
                node.rigid_body.sleep_timer = 0.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wind_pushes_opted_in_dynamic_bodies_by_mass_without_moving_static_bodies() {
        let mut scene = SceneGraph::new();
        let light = scene.add_root("Light block");
        let heavy = scene.add_root("Heavy block");
        let stationary = scene.add_root("Static block");
        let opted_out = scene.add_root("Unaffected block");
        for (id, body_type, mass, area) in [
            (light, RigidBodyType::Dynamic, 1.0, 1.0),
            (heavy, RigidBodyType::Dynamic, 10.0, 1.0),
            (stationary, RigidBodyType::Static, 1.0, 1.0),
            (opted_out, RigidBodyType::Dynamic, 1.0, 0.0),
        ] {
            let body = &mut scene.get_mut(id).unwrap().rigid_body;
            body.enabled = true;
            body.body_type = body_type;
            body.mass = mass;
            body.wind_area_m2 = area;
        }
        let mut environment = scene.environment().clone();
        environment.wind.enabled = true;
        environment.wind.direction_deg = 90.0;
        environment.wind.speed_mps = 8.0;
        scene.set_environment(environment);

        step(&mut scene, 0.0, 1.0 / 60.0);
        let velocity = |id| scene.get(id).unwrap().rigid_body.velocity;
        assert!(velocity(light).x > velocity(heavy).x);
        assert!(velocity(heavy).x > 0.0);
        assert!(velocity(light).z.abs() < 1e-6);
        assert_eq!(velocity(stationary), Vec3::ZERO);
        assert_eq!(velocity(opted_out), Vec3::ZERO);
    }
}
