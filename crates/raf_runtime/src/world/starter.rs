//! Fixed-step control and presentation state belongs to the running world.
use super::{InputSnapshot, PhysicsWorld, Uuid};
use glam::{Quat, Vec3};
use raf_core::scene::{
    Aabb, NodeColor, SceneGraph, SceneNode, SceneNodeId as Id, VariableValue as V,
};
mod fall;
mod interaction;
mod links;
pub use interaction::{InteractionMode, InteractionPrompt};
mod motion;
fn flag(n: &SceneNode, k: &str) -> bool {
    matches!(n.get_variable(k), Some(V::Bool(true)))
}
fn value(n: &SceneNode, k: &str, d: f32) -> f32 {
    match n.get_variable(k) {
        Some(V::Number(v)) if v.is_finite() => *v,
        _ => d,
    }
}
fn text<'a>(n: &'a SceneNode, k: &str, d: &'a str) -> &'a str {
    match n.get_variable(k) {
        Some(V::Text(v)) => v,
        _ => d,
    }
}
/// A binding may list several sources, for example "mouse:1,pad:1".
fn held(i: &InputSnapshot, k: &str) -> bool {
    k.split(',').any(|binding| {
        let binding = binding.trim();
        if binding.is_empty() {
            return false;
        }
        if let Some(m) = binding.strip_prefix("mouse:").and_then(|v| v.parse().ok()) {
            i.mouse_held.contains(&m)
        } else {
            i.keys_held.iter().any(|v| v.eq_ignore_ascii_case(binding))
        }
    })
}
#[derive(Default)]
pub(super) struct Gameplay {
    actor: Option<(Id, Uuid)>,
    camera: Option<(Id, Uuid)>,
    spawn: Vec3,
    velocity: Vec3,
    heading: f32,
    yaw: f32,
    pitch: f32,
    zoom: f32,
    phase: f32,
    time: f32,
    joints: std::collections::HashMap<String, (Id, Uuid, Vec3, Vec3, Vec3)>,
    fall: fall::Fall,
    landing: f32,
    vertical: f32,
    queued: f32,
    windup: f32,
    grounded: bool,
    lean: f32,
    reach: f32,
    reach_time: f32,
    hand_solver: Option<raf_core::scene::IkChain>,
    impact: Vec3,
    recoil: Vec3,
    recovery: f32,
    pub(super) prompt: Option<std::sync::Arc<InteractionPrompt>>,
    pending_contact: Option<f32>,
    links: Vec<links::Link>,
    target: Option<(Id, Uuid)>,
    near: Vec<Id>,
    cooldown: f32,
    hold: f32,
    slot: usize,
    prompt_stamp: u64,
    latched: bool,
    /// Seconds left where the player is steering the camera by hand.
    steer: f32,
    /// Target and action slot armed by the current input.
    trigger_target: Option<(Id, usize)>,
    /// Interactions fired this tick; drained by the runtime world and emitted
    /// to scripts as the "interaction" event with a payload record.
    pub(super) interactions: Vec<InteractionFired>,
}
/// One native proximity interaction that fired during a tick.
#[derive(Debug, Clone)]
pub(super) struct InteractionFired {
    pub actor: Uuid,
    pub target: Uuid,
    pub target_id: usize,
    pub kind: String,
    pub name: String,
    pub action: String,
    pub slot: usize,
    pub activated: bool,
    pub count: f32,
}
impl Gameplay {
    pub(super) fn new(s: &SceneGraph) -> Self {
        let Some((id, n)) = s
            .iter()
            .find(|(id, n)| s.is_valid_node(*id) && flag(n, "starter_player"))
            .or_else(|| {
                s.iter()
                    .find(|(id, n)| s.is_valid_node(*id) && flag(n, "interactor"))
            })
        else {
            return Self::default();
        };
        Self::for_node(s, id, n)
    }
    fn for_node(s: &SceneGraph, id: Id, n: &SceneNode) -> Self {
        let mut a = Self::default();
        a.actor = Some((id, n.uuid));
        a.spawn = n.position;
        a.heading = n.rotation.y.to_radians();
        a.yaw = a.heading;
        a.pitch = -0.19;
        let mut pending = n.children.clone();
        let mut seen = std::collections::HashSet::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(n) = s.get(id) {
                pending.extend_from_slice(&n.children);
                let role = text(n, "joint_role", &n.name);
                a.joints.insert(
                    role.to_string(),
                    (id, n.uuid, n.rotation, n.position, n.scale),
                );
            }
        }
        a.links = links::collect(s, &a);
        a
    }
    pub(super) fn others(&self, s: &SceneGraph) -> Vec<Self> {
        s.iter()
            .filter(|(id, n)| {
                s.is_valid_node(*id)
                    && self.actor.map(|v| v.0) != Some(*id)
                    && flag(n, "starter_player")
            })
            .map(|(id, n)| Self::for_node(s, id, n))
            .collect()
    }
    pub(super) fn target_uuid(&self) -> Option<Uuid> {
        self.target.map(|v| v.1)
    }
    pub(super) fn active(&self) -> bool {
        self.actor.is_some()
    }
    fn actor(&self, s: &SceneGraph) -> Option<Id> {
        self.actor
            .filter(|(id, u)| s.is_valid_node(*id) && s.get(*id).is_some_and(|n| n.uuid == *u))
            .map(|v| v.0)
    }
    pub(super) fn drive(
        &mut self,
        s: &mut SceneGraph,
        i: &InputSnapshot,
        dt: f32,
        p: &mut PhysicsWorld,
    ) {
        let Some(id) = self.actor(s) else { return };
        let n = s.get(id).unwrap();
        if !flag(n, "starter_player") {
            return;
        }
        if flag(n, "respawn") && n.position.y < value(n, "void_height", -40.) {
            let n = s.get_mut(id).unwrap();
            n.position = self.spawn;
            n.rigid_body.velocity = Vec3::ZERO;
            if let Some(c) = &mut n.character_controller {
                c.state = Default::default()
            }
            self.fall = Default::default();
            self.recovery = 0.;
            self.velocity = Vec3::ZERO;
            self.vertical = 0.;
            self.queued = 0.;
            self.windup = 0.;
            return;
        }
        let Some(c) = n.character_controller.as_ref() else {
            return;
        };
        let ground = c.state.grounded;
        let axis =
            |a, b| held(i, text(n, a, "")) as i32 as f32 - held(i, text(n, b, "")) as i32 as f32;
        let mut dir = Vec3::new(
            axis("move_right", "move_left"),
            0.,
            axis("move_back", "move_forward"),
        );
        if flag(n, "movement") {
            if held(i, "pad_look") || held(i, "mouse:0") || held(i, text(n, "focus", "mouse:1")) {
                self.yaw -= i.mouse_delta[0] * 0.005;
                self.pitch = (self.pitch - i.mouse_delta[1] * 0.004).clamp(-1.15, 0.6);
            }
            self.zoom = (self.zoom - i.mouse_wheel[1] * 0.01).clamp(-3., 8.);
            if text(n, "camera", "orbit") == "side" {
                dir.z = 0.;
                self.yaw = 0.;
            }
            dir = Quat::from_rotation_y(self.yaw) * dir.normalize_or_zero();
            let speed = if held(i, text(n, "run", "shift")) {
                value(n, "sprint", 6.8)
            } else {
                value(n, "speed", 3.4)
            };
            let grade = if ground {
                let normal = c.state.ground_normal;
                -dir.dot(normal) / normal.y.max(0.25)
            } else {
                0.
            };
            let effort = 1. + grade.clamp(0., 1.5) * 0.48;
            let goal = dir * (speed.clamp(0., 60.) / effort);
            // Discard velocity that the contact solver already removed. Otherwise
            // reversing off a wall first has to brake an invisible sprint.
            if ground && self.velocity.length_squared() > 0.01 {
                let actual = n.rigid_body.velocity * Vec3::new(1., 0., 1.);
                if actual.dot(self.velocity) < self.velocity.length_squared() * 0.1 {
                    self.velocity = actual.clamp_length_max(self.velocity.length());
                }
            }
            let style = text(n, "style", "balanced");
            let gain = match style {
                "responsive" => 8.,
                "grounded" => 0.63,
                _ => 1.,
            };
            let accel = if dir == Vec3::ZERO {
                value(n, "brake", 24.)
            } else {
                value(n, "acceleration", 19.)
            };
            let air = if ground {
                1.
            } else if text(n, "jump", "") == "arcade" {
                1.
            } else {
                value(n, "air_control", 0.24).clamp(0., 1.)
            };
            let change =
                (goal - self.velocity).clamp_length_max(accel.clamp(0., 200.) * dt * gain * air);
            self.velocity += change;
            if !ground {
                self.velocity += Vec3::new(value(n, "wind_x", 0.), 0., value(n, "wind_z", 0.))
                    .clamp_length_max(40.)
                    * dt;
            }
            self.lean += ((change.dot(Quat::from_rotation_y(self.heading) * Vec3::NEG_Z) / dt)
                .clamp(-16., 16.)
                - self.lean)
                * (1. - (-10. * dt).exp());
            if dir.length_squared() > 0.01 {
                let angle = (-dir.x).atan2(-dir.z) - self.heading;
                self.heading += angle
                    .sin()
                    .atan2(angle.cos())
                    .clamp(-10. * gain * dt, 10. * gain * dt);
            }
        }
        let mode = text(n, "jump", "off");
        if i.binding_pressed(text(n, "jump_key", "space")) && mode != "off" {
            self.queued = 0.14
        }
        let mut jump = false;
        if ground && self.queued > 0. {
            self.queued = 0.;
            if mode == "grounded" {
                self.windup = 0.115
            } else {
                jump = true
            }
        }
        self.queued = (self.queued - dt).max(0.);
        if self.windup > 0. {
            self.windup -= dt;
            jump = self.windup <= 0. && ground
        }
        let mut height = value(n, "jump_height", 1.1).clamp(0., 12.);
        if jump && matches!(mode, "parkour" | "adaptive") && dir != Vec3::ZERO {
            let ahead = dir * 1.1;
            if p.animation_cast(s, id, n.position - Vec3::Y * 0.5, ahead, 0.12)
                .is_some()
                && p.animation_cast(s, id, n.position + Vec3::Y * 1.2, ahead, 0.23)
                    .is_none()
            {
                let lip = p.animation_cast(
                    s,
                    id,
                    n.position + ahead + Vec3::Y * 1.1,
                    -Vec3::Y * 2.,
                    0.05,
                );
                height = if mode == "adaptive" {
                    lip.map_or(height, |(t, _)| {
                        (2.1 - t * 2. + 0.18).clamp(0.45, height.max(0.45) + 0.44)
                    })
                } else {
                    height + 0.44
                };
                self.velocity += dir * 1.2;
            }
        }
        let movement = flag(n, "movement");
        let mass = n.rigid_body.mass.max(0.01);
        let gravity_scale = value(n, "gravity_scale", 1.).clamp(0., 8.);
        let mut impulse = (n.rigid_body.impulse + n.rigid_body.force * dt) / mass;
        if !ground {
            let wind = s.environment().wind;
            if wind.enabled && wind.affects_physics {
                let rel = wind.velocity_at(n.position, self.time as f64)
                    - self.velocity
                    - Vec3::Y * c.state.vertical_velocity;
                impulse += rel
                    * (0.6125 * n.rigid_body.wind_area_m2 * rel.length() * dt / mass).clamp(0., 1.);
            }
        }
        let impulse = if impulse.is_finite() {
            impulse.clamp_length_max(80.)
        } else {
            Vec3::ZERO
        };
        self.velocity += Vec3::new(impulse.x, 0., impulse.z);
        self.impact += impulse;
        if impulse.length_squared() > 49. && flag(n, "knockdown") {
            self.recovery = 1.15;
        }
        if self.fall.active() {
            self.queued = 0.;
            self.windup = 0.;
            self.velocity *= (-dt * if ground { 10. } else { 0.35 }).exp();
            jump = false;
        }
        if self.recovery > 0. {
            self.velocity *= (-5. * dt).exp();
            jump = false;
        }
        if jump {
            self.fall
                .jump(s.world_matrix(id).transform_point3(Vec3::ZERO).y);
        }
        let n = s.get_mut(id).unwrap();
        n.rigid_body.impulse = Vec3::ZERO;
        n.rigid_body.force = Vec3::ZERO;
        n.rigid_body.gravity_scale = gravity_scale;
        if let Some(c) = &mut n.character_controller {
            c.state.vertical_velocity += impulse.y;
            if movement {
                c.state.desired_velocity = self.velocity;
            }
            if jump {
                c.jump_height = height;
                c.state.jump_requested = true;
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn place_camera(
        &mut self,
        s: &mut SceneGraph,
        p: &mut PhysicsWorld,
        id: Id,
        pos: Vec3,
        forward: Vec3,
        camera: Option<Uuid>,
        mode: &str,
    ) -> Vec3 {
        if mode == "none" || camera.is_none() {
            return pos;
        }
        let Some(node) = s.get(id) else { return pos };
        let distance = (value(node, "camera_distance", 4.2) + self.zoom).clamp(1., 16.);
        let pivot = pos + Vec3::Y * 0.49;
        let offset = if mode == "first" {
            forward * 0.36
        } else {
            -forward * distance
                + if mode == "shoulder" {
                    Quat::from_rotation_y(self.yaw) * Vec3::X * 0.55
                } else {
                    Vec3::ZERO
                }
        };
        let fraction = p
            .animation_cast(s, id, pivot, offset, 0.1)
            .map_or(1., |v| (v.0 - 0.035).max(0.));
        if self.camera.map(|v| v.1) != camera {
            self.camera = s
                .iter()
                .find(|(_, n)| Some(n.uuid) == camera)
                .map(|(i, n)| (i, n.uuid));
        }
        if let Some(n) = self
            .camera
            .and_then(|(i, _)| s.get_mut(i))
            .filter(|n| n.parent.is_none())
        {
            n.position = pivot + offset * fraction;
            n.rotation = Vec3::new(self.pitch.to_degrees(), self.yaw.to_degrees(), 0.);
            return n.position;
        }
        pos
    }
    pub(super) fn pose(
        &mut self,
        s: &mut SceneGraph,
        i: &InputSnapshot,
        dt: f32,
        p: &mut PhysicsWorld,
        enabled: bool,
        camera: Option<Uuid>,
        terrain: Option<&dyn crate::terrain::TerrainQuery>,
        gravity: Vec3,
    ) {
        let Some(id) = self.actor(s) else {
            self.prompt = None;
            return;
        };
        self.time += dt;
        let pos = s.world_matrix(id).transform_point3(Vec3::ZERO);
        let player = flag(s.get(id).unwrap(), "starter_player");
        let animate_flag = flag(s.get(id).unwrap(), "animate");
        let interactor_flag = flag(s.get(id).unwrap(), "interactor");
        if player && animate_flag {
            self.fall.update(s.get(id).unwrap(), pos, dt);
        } else {
            self.fall = Default::default();
        }
        let mode = if player {
            text(s.get(id).unwrap(), "camera", "orbit").to_owned()
        } else {
            String::new()
        };
        let mut forward = s
            .world_matrix(id)
            .transform_vector3(Vec3::NEG_Z)
            .normalize_or_zero();
        let mut eye = pos;
        if player {
            if mode == "side" {
                self.pitch = 0.;
                self.yaw = 0.;
            }
            let yaw = Quat::from_rotation_y(self.yaw);
            forward = yaw * Quat::from_rotation_x(self.pitch) * Vec3::NEG_Z;
            if mode != "none" && camera.is_some() {
                eye = self.place_camera(s, p, id, pos, forward, camera, &mode);
            }
        }
        let mut camera_turned = false;
        if enabled && !self.fall.active() && self.recovery <= 0. && interactor_flag {
            if eye == pos {
                if let Some(camera) = camera {
                    if self.camera.map(|v| v.1) != Some(camera) {
                        self.camera = s
                            .iter()
                            .find(|(_, n)| n.uuid == camera)
                            .map(|(id, n)| (id, n.uuid));
                    }
                    if let Some((cam, _)) = self.camera {
                        let view = s.world_matrix(cam);
                        eye = view.transform_point3(Vec3::ZERO);
                        forward = view.transform_vector3(Vec3::NEG_Z).normalize_or_zero();
                    }
                }
            }
            let turn_camera = player
                && matches!(mode.as_str(), "orbit" | "shoulder" | "first")
                && camera.is_some()
                && eye != pos;
            camera_turned = self.focus(s, p, id, pos, eye, forward, turn_camera, i, dt);
        } else {
            self.prompt = None;
            self.pending_contact = None;
            self.reach_time = 0.;
            if self.target.take().is_some() {
                s.get_mut(id)
                    .unwrap()
                    .set_variable("focus_target", V::Entity(None));
                self.latched = false;
                self.hold = 0.;
                self.cooldown = 0.;
            }
        }
        // Focus locks the orbit camera on the chosen target. Re-place the
        // camera after focus so the turn lands in the same rendered frame.
        if camera_turned && player && mode != "none" && camera.is_some() {
            let yaw = Quat::from_rotation_y(self.yaw);
            let forward = yaw * Quat::from_rotation_x(self.pitch) * Vec3::NEG_Z;
            let _ = self.place_camera(s, p, id, pos, forward, camera, &mode);
        }
        if player && animate_flag {
            self.animate(s, p, id, dt, terrain);
            if self.fall.active() {
                self.simulate_fall(s, p, id, pos, dt, terrain, gravity);
            }
        }
        for link in &self.links {
            link.fit(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raf_core::project::starter::{bind, Starter};
    #[test]
    fn starter_default_landing_braces_and_recovers_without_ragdoll() {
        let mut scene = SceneGraph::new();
        let id = Starter::suggested()
            .spawn(&mut scene, "Test", Vec3::Y * 5.)
            .unwrap();
        let n = scene.get_mut(id).unwrap();
        assert_eq!(text(n, "fall_mode", ""), "balance");
        n.character_controller.as_mut().unwrap().state.up = Vec3::Y;
        let mut fall = fall::Fall::default();
        let mut peak = 0_f32;
        for step in 0..125 {
            let time = step as f32 / 60.;
            let y = (5. - 4.905 * time * time).max(1.);
            n.character_controller.as_mut().unwrap().state.grounded = y == 1.;
            n.rigid_body.velocity.y = if y == 1. { 0. } else { -9.81 * time };
            fall.update(n, Vec3::Y * y, 1. / 60.);
            assert!(!fall.active());
            if step == 50 {
                assert!(fall.brace > 0.85);
            }
            peak = peak.max(fall.compression);
        }
        assert!(peak > 0.17 && fall.compression < 0.002);
    }

    #[test]
    fn starter_physical_fall_recovers_and_normal_jump_stays_controlled() {
        let mut scene = SceneGraph::new();
        let id = Starter {
            ragdoll: true,
            ..Starter::suggested()
        }
        .spawn(&mut scene, "Test", Vec3::Y * 5.)
        .unwrap();
        let floor = scene.add_root_with_primitive("floor", raf_core::scene::Primitive::Cube);
        let n = scene.get_mut(floor).unwrap();
        n.position = Vec3::NEG_Y * 0.5;
        n.collider.collider_type = raf_core::scene::ColliderType::Aabb;
        n.collider.aabb = Aabb {
            min: Vec3::new(-10., -0.5, -10.),
            max: Vec3::new(10., 0.5, 10.),
        };
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let mut actor = Gameplay::new(&scene);
        let mut saw_fall = false;
        let mut jumped = false;
        for tick in 0..270 {
            let mut input = InputSnapshot::default();
            if tick == 170 {
                input.keys_pressed.push("space".into());
            }
            actor.drive(&mut scene, &input, 1. / 60., &mut physics);
            physics.step(&mut scene, 1. / 60.).unwrap();
            actor.pose(
                &mut scene,
                &input,
                1. / 60.,
                &mut physics,
                false,
                None,
                None,
                Vec3::NEG_Y * 9.81,
            );
            let head = scene
                .world_matrix(actor.joints["Head"].0)
                .transform_point3(Vec3::ZERO);
            assert!(head.is_finite());
            if tick < 160 {
                saw_fall |= actor.fall.active() && head.y < 1.25;
            } else {
                assert!(!actor.fall.active());
                jumped |= scene.get(id).unwrap().position.y > 1.4;
            }
        }
        assert!(
            saw_fall && jumped && actor.grounded,
            "fall {saw_fall} jump {jumped}"
        );
    }

    #[test]
    fn starter_local_profiles_and_void_recovery() {
        let mut scene = SceneGraph::new();
        let first = Starter::suggested()
            .spawn(&mut scene, "One", Vec3::Y)
            .unwrap();
        let second = Starter::suggested()
            .spawn(&mut scene, "Two", Vec3::X * 3. + Vec3::Y)
            .unwrap();
        let mut a = Gameplay::new(&scene);
        let mut b = a.others(&scene);
        assert_eq!(b.len(), 1);
        let mut input = InputSnapshot::default();
        input.keys_held.push("i".into());
        let mut p = PhysicsWorld::prepare(&scene).unwrap();
        a.drive(&mut scene, &input, 0.016, &mut p);
        b[0].drive(&mut scene, &input, 0.016, &mut p);
        assert_eq!(a.velocity, Vec3::ZERO);
        assert!(b[0].velocity.z < 0.);
        scene.get_mut(first).unwrap().position.y = -100.;
        a.drive(&mut scene, &input, 0.016, &mut p);
        assert_eq!(scene.get(first).unwrap().position, Vec3::Y);
        assert_eq!(scene.get(second).unwrap().position.x, 3.);
    }
    #[test]
    fn starter_movement_jump_focus_and_occlusion() {
        let mut scene = SceneGraph::new();
        let id = Starter::suggested()
            .spawn(&mut scene, "Test", Vec3::new(0., 1.01, 0.))
            .unwrap();
        let mut cube = |pos: Vec3, size: Vec3| {
            let j = scene.add_root_with_primitive("test", raf_core::scene::Primitive::Cube);
            let n = scene.get_mut(j).unwrap();
            n.collider.collider_type = raf_core::scene::ColliderType::Aabb;
            n.collider.aabb = Aabb {
                min: -size / 2.,
                max: size / 2.,
            };
            n.position = pos;
            j
        };
        cube(Vec3::new(0., -0.5, 0.), Vec3::new(30., 1., 30.));
        let other = cube(Vec3::new(0., 1., -1.1), Vec3::ONE);
        bind(&mut scene, other);
        let mut g = Gameplay::new(&scene);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let mut i = InputSnapshot::default();
        let tick =
            |g: &mut Gameplay, s: &mut SceneGraph, p: &mut PhysicsWorld, i: &InputSnapshot| {
                let dt = 1. / 60.;
                g.drive(s, i, dt, p);
                p.step(s, dt).unwrap();
                g.pose(s, i, dt, p, true, None, None, Vec3::NEG_Y * 9.81);
            };
        for _ in 0..20 {
            tick(&mut g, &mut scene, &mut physics, &i);
        }
        assert!(g.grounded);
        assert!(g.prompt.as_ref().is_some_and(|v| v.close && !v.focused));
        i.mouse_held.push(1);
        i.keys_held.push("e".into());
        let hand = g.joints["RightHand"].0;
        for frame in 1..=24 {
            tick(&mut g, &mut scene, &mut physics, &i);
            let palm = scene.world_matrix(hand).transform_point3(Vec3::ZERO);
            assert!(palm.z > -0.6, "penetration at {frame}: {palm:?}");
            if (13..=19).contains(&frame) {
                assert!(palm.z < -0.48, "missed contact at {frame}: {palm:?}");
            }
        }
        assert!(scene.world_matrix(hand).transform_point3(Vec3::ZERO).z > -0.48);
        assert_eq!(
            value(scene.get(other).unwrap(), "interaction_count", 0.),
            1.
        );
        assert!(g.prompt.is_some());
        assert!(g.hand_solver.is_some());
        let elbow = g.joints["RightElbow"].0;
        let mesh = g.joints["RightElbowSegment"].0;
        scene.get_mut(hand).unwrap().position.y = -0.5;
        tick(&mut g, &mut scene, &mut physics, &i);
        assert_eq!(scene.get(mesh).unwrap().parent, Some(elbow));
        assert!((scene.get(mesh).unwrap().position.y + 0.25).abs() < 0.001);
        i.keys_held.clear();
        tick(&mut g, &mut scene, &mut physics, &i);
        i.keys_pressed
            .push(format!("interaction:{}", Uuid::new_v4()));
        tick(&mut g, &mut scene, &mut physics, &i);
        assert_eq!(
            value(scene.get(other).unwrap(), "interaction_count", 0.),
            1.
        );
        for _ in 0..12 {
            tick(&mut g, &mut scene, &mut physics, &i);
        }
        i.keys_pressed
            .push(format!("interaction:{}", scene.get(other).unwrap().uuid));
        tick(&mut g, &mut scene, &mut physics, &i);
        i.keys_pressed.clear();
        for _ in 0..13 {
            tick(&mut g, &mut scene, &mut physics, &i);
        }
        assert_eq!(
            value(scene.get(other).unwrap(), "interaction_count", 0.),
            2.
        );
        let wall = scene.add_root("Wall");
        let n = scene.get_mut(wall).unwrap();
        n.position = Vec3::NEG_Z * 0.49 + Vec3::Y;
        n.collider.collider_type = raf_core::scene::ColliderType::Aabb;
        n.collider.aabb = Aabb {
            min: Vec3::splat(-0.2),
            max: Vec3::splat(0.2),
        };
        physics = PhysicsWorld::prepare(&scene).unwrap();
        tick(&mut g, &mut scene, &mut physics, &i);
        assert!(g.prompt.is_none());
        i = InputSnapshot::default();
        i.keys_pressed.push("space".into());
        i.keys_held.push("d".into());
        for _ in 0..12 {
            tick(&mut g, &mut scene, &mut physics, &i);
            i.clear_edges();
        }
        let pos = scene.get(id).unwrap().position;
        assert!(pos.y > 1.3 && pos.x > 0.05, "{pos:?}");
        for _ in 0..72 {
            tick(&mut g, &mut scene, &mut physics, &InputSnapshot::default());
        }
        assert!(g.grounded);
    }
    #[test]
    fn starter_proximity_focus_turns_camera_and_lists_actions() {
        let mut scene = SceneGraph::new();
        let _player = Starter::suggested()
            .spawn(&mut scene, "Test", Vec3::new(0., 1.02, 0.))
            .unwrap();
        let ground = scene.add_root_with_primitive("Ground", raf_core::scene::Primitive::Cube);
        {
            let n = scene.get_mut(ground).unwrap();
            n.position = Vec3::new(0., -0.5, 0.);
            n.scale = Vec3::new(30., 1., 30.);
            n.collider.collider_type = raf_core::scene::ColliderType::Aabb;
            n.collider.aabb = Aabb {
                min: Vec3::splat(-0.5),
                max: Vec3::splat(0.5),
            };
        }
        let switch = scene.add_root_with_primitive("Switch", raf_core::scene::Primitive::Cube);
        {
            let n = scene.get_mut(switch).unwrap();
            n.position = Vec3::new(0., 0.65, -0.9);
            n.scale = Vec3::new(0.7, 1.3, 0.7);
            n.collider.collider_type = raf_core::scene::ColliderType::Aabb;
            n.collider.aabb = Aabb {
                min: Vec3::splat(-0.5),
                max: Vec3::splat(0.5),
            };
            n.set_variable("switch_color", V::Bool(true));
            n.set_variable("key2", V::Text("q".into()));
            n.set_variable("action2", V::Text("open".into()));
        }
        bind(&mut scene, switch);
        let camera = scene.add_root("Camera");
        scene.get_mut(camera).unwrap().game_camera =
            Some(raf_core::runtime_config::GameCamera::default());
        let camera_uuid = scene.get(camera).unwrap().uuid;
        let mut g = Gameplay::new(&scene);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let mut input = InputSnapshot::default();
        let tick =
            |g: &mut Gameplay, s: &mut SceneGraph, p: &mut PhysicsWorld, i: &InputSnapshot| {
                let dt = 1. / 60.;
                g.drive(s, i, dt, p);
                p.step(s, dt).unwrap();
                g.pose(
                    s,
                    i,
                    dt,
                    p,
                    true,
                    Some(camera_uuid),
                    None,
                    Vec3::NEG_Y * 9.81,
                );
            };
        for _ in 0..30 {
            tick(&mut g, &mut scene, &mut physics, &input);
        }
        let prompt = g.prompt.clone().expect("proximity prompt");
        assert!(prompt.close && !prompt.focused, "{prompt:?}");
        assert_eq!(prompt.rows.len(), 2);
        assert_eq!(prompt.rows[1].keys[0], "q");
        // Camera facing away must not hide the proximity prompt.
        g.yaw = 2.4;
        tick(&mut g, &mut scene, &mut physics, &input);
        assert!(g
            .prompt
            .as_ref()
            .is_some_and(|prompt| prompt.close && !prompt.focused));
        // Holding focus slowly turns the camera back toward the switch.
        input.mouse_held.push(1);
        for _ in 0..90 {
            tick(&mut g, &mut scene, &mut physics, &input);
        }
        assert!(g.prompt.as_ref().is_some_and(|prompt| prompt.focused));
        assert!(
            g.yaw.cos() > 0.95,
            "camera did not turn to target: {}",
            g.yaw
        );
    }

    #[test]
    fn starter_list_mode_disambiguates_duplicated_action_keys() {
        let mut scene = SceneGraph::new();
        let player = Starter::suggested()
            .spawn(&mut scene, "Test", Vec3::new(0., 1.02, 0.))
            .unwrap();
        let ground = scene.add_root_with_primitive("Ground", raf_core::scene::Primitive::Cube);
        {
            let n = scene.get_mut(ground).unwrap();
            n.position = Vec3::new(0., -0.5, 0.);
            n.scale = Vec3::new(30., 1., 30.);
            n.collider.collider_type = raf_core::scene::ColliderType::Aabb;
            n.collider.aabb = Aabb {
                min: Vec3::splat(-0.5),
                max: Vec3::splat(0.5),
            };
        }
        let box_at = |scene: &mut SceneGraph, position: Vec3| {
            let id = scene.add_root_with_primitive("Box", raf_core::scene::Primitive::Cube);
            {
                let n = scene.get_mut(id).unwrap();
                n.position = position;
                n.scale = Vec3::new(0.7, 1.3, 0.7);
                n.collider.collider_type = raf_core::scene::ColliderType::Aabb;
                n.collider.aabb = Aabb {
                    min: Vec3::splat(-0.5),
                    max: Vec3::splat(0.5),
                };
            }
            id
        };
        let first = box_at(&mut scene, Vec3::new(0., 0.65, -0.9));
        let second = box_at(&mut scene, Vec3::new(-1.2, 0.65, -2.));
        bind(&mut scene, first);
        bind(&mut scene, second);
        scene
            .get_mut(second)
            .unwrap()
            .set_variable("contact_distance", V::Number(2.));
        {
            let n = scene.get_mut(player).unwrap();
            n.set_variable("interaction_mode", V::Text("all".into()));
            n.set_variable("interaction_extra_keys", V::Text("f,r".into()));
        }
        let mut g = Gameplay::new(&scene);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let mut input = InputSnapshot::default();
        let tick =
            |g: &mut Gameplay, s: &mut SceneGraph, p: &mut PhysicsWorld, i: &InputSnapshot| {
                let dt = 1. / 60.;
                g.drive(s, i, dt, p);
                p.step(s, dt).unwrap();
                g.pose(s, i, dt, p, true, None, None, Vec3::NEG_Y * 9.81);
            };
        for _ in 0..30 {
            tick(&mut g, &mut scene, &mut physics, &input);
        }
        let prompt = g.prompt.clone().expect("list prompt");
        assert_eq!(prompt.mode, InteractionMode::All);
        assert_eq!(prompt.rows.len(), 2, "{prompt:?}");
        let compound = prompt
            .rows
            .iter()
            .find(|row| row.keys.len() == 2)
            .expect("disambiguated row");
        assert_eq!(compound.keys[0], "e");
        assert_ne!(compound.keys[1], "e");
        // Only the target that owns the extra key reacts to it.
        let extra = compound.keys[1].clone();
        let owner = prompt
            .candidates
            .iter()
            .find(|candidate| candidate.extra_key == extra)
            .expect("owner candidate")
            .uuid;
        input.keys_pressed.push(extra);
        tick(&mut g, &mut scene, &mut physics, &input);
        let owner_id = scene
            .iter()
            .find(|(_, n)| n.uuid == owner)
            .map(|(id, _)| id)
            .expect("owner node");
        assert_eq!(
            value(scene.get(owner_id).unwrap(), "interaction_count", 0.),
            1.
        );
        let other = scene
            .iter()
            .find(|(_, n)| n.uuid != owner && n.name == "Box")
            .map(|(id, _)| id)
            .expect("other node");
        assert_eq!(
            value(scene.get(other).unwrap(), "interaction_count", 0.),
            0.
        );
    }
}
