//! Fixed-step particle ragdoll for the starter skeleton. The movement capsule
//! retains gameplay ownership. Only a hard fall allocates the solver.
use super::*;
use crate::terrain::TerrainQuery;
use raf_core::scene::animation::{degrees, to_quat};

#[derive(Default)]
pub(super) struct Fall {
    pub(super) incline: f32,
    pub(super) brace: f32,
    pub(super) compression: f32,
    compression_speed: f32,
    origin: Option<f32>,
    jumping: bool,
    peak_speed: f32,
    elapsed: f32,
    duration: f32,
    weight: f32,
    doll: Option<Box<Doll>>,
}
impl Fall {
    pub(super) fn active(&self) -> bool {
        self.duration > 0.
    }
    pub(super) fn jump(&mut self, y: f32) {
        self.origin = Some(y);
        self.jumping = true;
        self.peak_speed = 0.;
    }
    pub(super) fn update(&mut self, n: &SceneNode, pos: Vec3, dt: f32) {
        let Some(c) = &n.character_controller else {
            return;
        };
        let mode = text(n, "fall_mode", "balance");
        if mode == "off" || c.state.up.y < 0.9 {
            *self = Self::default();
            return;
        }
        let grounded = c.state.grounded;
        let base = *self.origin.get_or_insert(pos.y);
        let drop = (base - pos.y).max(0.);
        let threshold = value(n, "fall_height", 2.4).clamp(0.4, 100.);
        let impact = value(n, "fall_impact", 6.2).clamp(1., 80.);
        // Critically damped response in metres. A hard landing loads the legs
        // first, then restores posture without locking the movement controller.
        if grounded && self.peak_speed > 1.5 && !self.active() {
            let speed = (self.peak_speed - 1.5).max(0.);
            self.compression_speed = (speed * 0.83).min(8.);
        }
        let rate = 11.0;
        let decay = (-rate * dt).exp();
        let slope = self.compression_speed + rate * self.compression;
        self.compression = ((self.compression + slope * dt) * decay).clamp(0., 0.29);
        self.compression_speed = (self.compression_speed - rate * slope * dt) * decay;
        if !grounded {
            self.peak_speed = self.peak_speed.max(-n.rigid_body.velocity.y);
        }
        // A jump returning to its launch elevation never counts as a fall.
        let accidental = !self.jumping || drop > 0.65;
        let target = if accidental && !grounded {
            ((drop - 0.18) / 0.85).clamp(0., 1.)
        } else {
            0.
        };
        self.brace += (target - self.brace) * (1. - (-10. * dt).exp());
        if !self.active()
            && mode == "physical"
            && accidental
            && drop >= threshold
            && self.peak_speed >= impact
        {
            self.duration = value(n, "get_up_seconds", 1.35).clamp(0.45, 6.);
            self.elapsed = 0.;
        }
        if self.active() {
            if grounded {
                self.elapsed += dt;
            }
            let recovery = ((self.elapsed / self.duration - 0.53) / 0.47).clamp(0., 1.);
            self.weight =
                (self.weight + dt * 8.).min(1. - recovery * recovery * (3. - 2. * recovery));
            if self.elapsed >= self.duration || mode != "physical" {
                self.duration = 0.;
                self.doll = None;
                self.weight = 0.;
            }
        }
        if grounded {
            self.origin = Some(pos.y);
            self.jumping = false;
            self.peak_speed = 0.;
        }
    }
}

// Pelvis, neck, head and two particles per limb. Distance constraints use
// measured bind lengths so replacement rigs can change their proportions.
const ROLES: [&str; 11] = [
    "Spine",
    "Neck",
    "Head",
    "LeftKnee",
    "LeftFoot",
    "RightKnee",
    "RightFoot",
    "LeftElbow",
    "LeftHand",
    "RightElbow",
    "RightHand",
];
const EDGES: [(usize, usize); 10] = [
    (0, 1),
    (1, 2),
    (0, 3),
    (3, 4),
    (0, 5),
    (5, 6),
    (1, 7),
    (7, 8),
    (1, 9),
    (9, 10),
];
struct Doll {
    x: [Vec3; 11],
    previous: [Vec3; 11],
    lengths: [f32; 10],
}
impl Doll {
    fn new(x: [Vec3; 11], v: Vec3, forward: Vec3, dt: f32) -> Self {
        let previous = std::array::from_fn(|i| {
            let spin = if i == 1 || i == 2 {
                1.65
            } else if matches!(i, 4 | 6) {
                -0.85
            } else {
                0.
            };
            x[i] - (v + forward * spin) * dt
        });
        Self {
            x,
            previous,
            lengths: EDGES.map(|(a, b)| x[a].distance(x[b])),
        }
    }
    fn constrain(&mut self, a: usize, b: usize, length: f32) {
        let axis = self.x[b] - self.x[a];
        let len = axis.length();
        if len < 1e-5 {
            return;
        }
        let correction = axis * ((len - length) / len);
        let share = if a < 2 { 0.25 } else { 0.5 };
        self.x[a] += correction * share;
        self.x[b] -= correction * (1. - share);
    }
    fn step(
        &mut self,
        scene: &SceneGraph,
        p: &mut PhysicsWorld,
        id: Id,
        root: Vec3,
        gravity: Vec3,
        dt: f32,
        terrain: Option<&dyn TerrainQuery>,
    ) {
        let old = self.x;
        for i in 0..11 {
            let velocity = (old[i] - self.previous[i]) * (-1.3 * dt).exp();
            self.x[i] += velocity + gravity * dt * dt;
        }
        self.previous = old;
        for _ in 0..5 {
            self.x[0] = root + (self.x[0] - root).clamp_length_max(0.91);
            for (index, (a, b)) in EDGES.iter().copied().enumerate() {
                self.constrain(a, b, self.lengths[index]);
            }
            // Keep the head from folding into the chest and the limbs from
            // collapsing into one another.
            for (a, b, min) in [
                (0, 2, (self.lengths[0] + self.lengths[1]) * 0.89),
                (3, 5, 0.12),
                (7, 9, 0.18),
            ] {
                if self.x[a].distance_squared(self.x[b]) < min * min {
                    self.constrain(a, b, min);
                }
            }
        }
        for i in 0..11 {
            let radius = match i {
                0 | 1 => 0.09,
                2 => 0.22,
                _ => 0.045,
            };
            let delta = self.x[i] - old[i];
            let mut contact = None;
            if let Some((time, normal)) = p.animation_cast(scene, id, old[i], delta, radius) {
                let tail = delta * (1. - time);
                self.x[i] = old[i] + delta * time + tail - normal * tail.dot(normal).min(0.)
                    + normal * 0.001;
                contact = Some(normal);
            }
            if let Some(hit) = terrain.and_then(|t| t.sample_at(self.x[i].x, self.x[i].z)) {
                if self.x[i].y < hit.height_m + radius {
                    self.x[i].y = hit.height_m + radius;
                    contact = Some(hit.normal);
                }
            }
            if let Some(normal) = contact {
                let v = self.x[i] - old[i];
                self.previous[i] = self.x[i] - (v - normal * v.dot(normal)) * 0.72;
            }
        }
    }
}
impl Gameplay {
    pub(super) fn simulate_fall(
        &mut self,
        s: &mut SceneGraph,
        p: &mut PhysicsWorld,
        id: Id,
        pos: Vec3,
        dt: f32,
        terrain: Option<&dyn TerrainQuery>,
        gravity: Vec3,
    ) {
        let mut ids = [Id(0); 11];
        for (index, key) in ROLES.iter().enumerate() {
            let Some(&(joint, u, ..)) = self.joints.get(*key) else {
                return;
            };
            if !s.get(joint).is_some_and(|n| n.uuid == u) {
                return;
            }
            ids[index] = joint;
        }
        let actor = s.get(id).unwrap();
        let gravity = gravity * actor.rigid_body.gravity_scale;
        if self.fall.doll.is_none() {
            let pose = ids.map(|joint| s.world_matrix(joint).transform_point3(Vec3::ZERO));
            let v = actor.rigid_body.velocity.clamp_length_max(24.);
            self.fall.doll = Some(Box::new(Doll::new(
                pose,
                v,
                Quat::from_rotation_y(self.heading) * Vec3::NEG_Z,
                dt,
            )));
        }
        let doll = self.fall.doll.as_mut().unwrap();
        doll.step(s, p, id, pos, gravity, dt, terrain);
        let x = doll.x;
        let w = self.fall.weight;
        let basis = s.world_matrix(id);
        if basis.determinant().abs() < 1e-8 {
            return;
        }
        let inv = basis.inverse();
        let Some(&(body, uuid, ..)) = self.joints.get("Body") else {
            return;
        };
        if let Some(n) = s.get_mut(body).filter(|n| n.uuid == uuid) {
            let yaw = Quat::from_rotation_y(self.heading);
            let axis = inv.transform_vector3(x[1] - x[0]).normalize_or_zero();
            if axis == Vec3::ZERO {
                return;
            }
            let q = Quat::from_rotation_arc(Vec3::Y, axis) * yaw;
            n.position = n
                .position
                .lerp(inv.transform_point3(x[0]) - q * self.joints["Spine"].3, w);
            n.rotation = degrees(to_quat(n.rotation).slerp(q, w));
        }
        // Rotate parent first. The following segment sees its updated frame.
        for (role, tip, next) in [
            ("Neck", 2, "Head"),
            ("LeftHip", 3, "LeftKnee"),
            ("LeftKnee", 4, "LeftFoot"),
            ("RightHip", 5, "RightKnee"),
            ("RightKnee", 6, "RightFoot"),
            ("LeftShoulder", 7, "LeftElbow"),
            ("LeftElbow", 8, "LeftHand"),
            ("RightShoulder", 9, "RightElbow"),
            ("RightElbow", 10, "RightHand"),
        ] {
            let Some(&(joint, u, ..)) = self.joints.get(role) else {
                continue;
            };
            let Some(n) = s.get(joint).filter(|n| n.uuid == u) else {
                continue;
            };
            let Some(parent) = n.parent else { continue };
            let matrix = s.world_matrix(parent);
            if matrix.determinant().abs() < 1e-8 {
                continue;
            }
            let Some(dir) =
                (matrix.inverse().transform_point3(x[tip]) - n.position).try_normalize()
            else {
                continue;
            };
            let Some(rest) = self.joints[next].3.try_normalize() else {
                continue;
            };
            let initial = to_quat(n.rotation);
            let target = Quat::from_rotation_arc(initial * rest, dir) * initial;
            s.get_mut(joint).unwrap().rotation = degrees(initial.slerp(target, w));
        }
    }
}
