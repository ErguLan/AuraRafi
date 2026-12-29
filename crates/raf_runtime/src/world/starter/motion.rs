//! Distance-driven gait with independent foot probes and a two-link leg solve.
use super::*;
impl Gameplay {
    fn joint(&self, s: &mut SceneGraph, key: &str, rotation: Vec3, offset: Vec3, scale: Vec3) {
        if let Some(&(id, u, r, t, z)) = self.joints.get(key) {
            if let Some(n) = s.get_mut(id).filter(|n| n.uuid == u) {
                n.rotation = r + rotation;
                n.position = t + offset;
                n.scale = z * scale;
            }
        }
    }
    pub(super) fn animate(
        &mut self,
        s: &mut SceneGraph,
        p: &mut PhysicsWorld,
        id: Id,
        dt: f32,
        terrain: Option<&dyn crate::terrain::TerrainQuery>,
    ) {
        let n = s.get(id).unwrap();
        let Some(c) = &n.character_controller else {
            return;
        };
        let pos = s.world_matrix(id).transform_point3(Vec3::ZERO);
        self.recovery = (self.recovery - dt).max(0.);
        let downed = (self.recovery * 2.5).min(1.) * ((1.15 - self.recovery) * 5.).clamp(0., 1.);
        self.recoil += (self.impact * 9. - self.recoil * 12.) * dt;
        self.impact *= (-9. * dt).exp();
        let v = n.rigid_body.velocity;
        let speed = Vec3::new(v.x, 0., v.z).length();
        let facing = Quat::from_rotation_y(self.heading) * Vec3::NEG_Z;
        let grade = if c.state.grounded {
            (-c.state.ground_normal.dot(facing) / c.state.ground_normal.y.max(0.2)).clamp(-1., 1.)
        } else {
            0.
        };
        self.fall.incline += (grade - self.fall.incline) * (1. - (-dt * 11.).exp());
        let incline = self.fall.incline;
        let brace = self.fall.brace;
        let run = ((speed - 2.6) / 3.8).clamp(0., 1.);
        let stride = (value(n, "walk_stride", 1.65) * (1. - run)
            + value(n, "run_stride", 2.65) * run)
            .clamp(0.35, 4.)
            * (1. - 0.28 * incline.abs());
        let grounded = c.state.grounded;
        if grounded {
            self.phase = (self.phase + speed * dt / stride).fract();
            if !self.grounded {
                self.landing = (-self.vertical * 0.018).clamp(0., 0.29);
            }
        }
        self.grounded = grounded;
        self.vertical = v.y;
        self.landing *= (-10. * dt).exp();
        let absorb = if text(n, "fall_mode", "balance") == "off" {
            self.landing
        } else {
            self.fall.compression
        };
        let crouch = absorb + if self.windup > 0. { 0.13 } else { 0. };
        let wave = (self.phase * std::f32::consts::TAU).sin();
        let strength = (speed / 1.2).min(1.);
        let breath = (self.time * 2.75).sin();
        let drop = crouch + strength * wave.abs() * 0.046 + downed * 0.71;
        let body_rot = Quat::from_rotation_y(self.heading);
        let gaze = self
            .target
            .map(|(j, _)| s.world_matrix(j).transform_point3(Vec3::ZERO) - pos);
        let local = body_rot.inverse() * gaze.unwrap_or(Vec3::NEG_Z);
        let look = if gaze.is_some() {
            (-local.x).atan2(-local.z).to_degrees().clamp(-58., 58.)
        } else {
            0.
        };
        let (eye, tilt, roll) = match text(n, "expression", "neutral") {
            "happy" => (0.4, 9., 6.),
            "angry" => (0.55, -18., 0.),
            "tired" => (0.42, 0., -9.),
            "surprised" => (1.34, 0., 0.),
            "curious" => (1.1, 0., 14.),
            "pain" => (0.1, 8., -12.),
            "fear" => (1.22, -5., -6.),
            _ => (1., 0., 0.),
        };
        let blink = ((self.time % 3.87 - 3.72).abs() * 14.).clamp(0.04, 1.);
        self.reach_time = (self.reach_time - dt).max(0.);
        if let Some(left) = self.pending_contact {
            let duration = self
                .target
                .and_then(|(j, _)| s.get(j))
                .map_or(0.18, |target| {
                    value(target, "reach_seconds", 0.18).clamp(0.04, 2.)
                });
            let t = (1. - (left - dt) / duration).clamp(0., 1.);
            self.reach = t * t * (3. - 2. * t);
        } else if self.reach_time > 0. {
            self.reach = 1.;
        } else {
            self.reach *= (-18. * dt).exp();
        }
        let recoil = body_rot.inverse() * self.recoil;
        self.joint(
            s,
            "Body",
            Vec3::new(84. * downed, self.heading.to_degrees() - n.rotation.y, 0.),
            Vec3::new(0.027 * strength * wave, -drop, 0.),
            Vec3::ONE,
        );
        self.joint(
            s,
            "Spine",
            Vec3::new(
                -self.lean * 0.57
                    - 12. * run
                    - crouch * 61.
                    - incline * 20. * strength
                    - brace * 19.
                    + breath
                    + (recoil.z * 9.).clamp(-20., 20.),
                -wave * strength * 11.,
                wave * strength * 3. - (recoil.x * 9.).clamp(-28., 28.),
            ),
            Vec3::Y * breath * 0.006,
            Vec3::ONE,
        );
        self.joint(
            s,
            "Neck",
            Vec3::new(
                6. * run
                    + if gaze.is_some() {
                        local
                            .y
                            .atan2(local.x.hypot(local.z))
                            .to_degrees()
                            .clamp(-30., 30.)
                    } else {
                        breath * 2.
                    },
                look,
                roll,
            ),
            Vec3::ZERO,
            Vec3::ONE,
        );
        for (k, hip, knee, arm, elbow, eye_id) in [
            (
                -1.0f32,
                "LeftHip",
                "LeftKnee",
                "LeftShoulder",
                "LeftElbow",
                "LeftEye",
            ),
            (
                1.,
                "RightHip",
                "RightKnee",
                "RightShoulder",
                "RightElbow",
                "RightEye",
            ),
        ] {
            let t = (self.phase + if k < 0. { 0.5 } else { 0. }).fract();
            let swing = ((t - 0.5) * 2.).max(0.);
            let step = if t < 0.5 {
                0.25 - t
            } else {
                -0.25 + swing * swing * (3. - 2. * swing) * 0.5
            };
            let mut z = -step * stride * strength;
            let mut lift = (swing * std::f32::consts::PI).sin() * (0.14 + run * 0.14) * strength;
            if grounded {
                let sample = pos + body_rot * Vec3::new(k * 0.14, -0.5, z);
                let box_height = p
                    .animation_cast(s, id, sample, -Vec3::Y * 0.96, 0.025)
                    .filter(|(_, normal)| normal.y > 0.45)
                    .map(|(f, _)| sample.y - 0.96 * f - 0.025);
                let ground = terrain
                    .and_then(|t| t.height_at(sample.x, sample.z))
                    .filter(|y| *y <= sample.y && *y >= sample.y - 0.96);
                if let Some(y) = box_height.into_iter().chain(ground).max_by(f32::total_cmp) {
                    lift += (y - (pos.y - 1.)).clamp(-0.2, 0.3);
                }
                lift += swing * (1. - swing) * 0.36 * incline.max(0.) * strength;
            } else {
                z = k * 0.22;
                lift = 0.14 + 0.08 * k + brace * (0.09 + k * 0.05 * (self.time * 9.).sin());
            }
            let down = (0.862 - drop - lift).max(0.16);
            let len = self
                .joints
                .get(knee)
                .map_or(0.44, |j| j.3.length().max(0.05));
            let bend = (down.hypot(z) / (2. * len))
                .clamp(0., 1.)
                .acos()
                .to_degrees();
            self.joint(
                s,
                hip,
                Vec3::X * ((-z).atan2(down).to_degrees() + bend),
                Vec3::ZERO,
                Vec3::ONE,
            );
            self.joint(s, knee, Vec3::X * (-2. * bend), Vec3::ZERO, Vec3::ONE);
            let reach = if k > 0. { self.reach } else { 0. };
            let sweep = -k * wave * strength * (31. + run * 18.) + absorb * 92.;
            self.joint(
                s,
                arm,
                Vec3::new(
                    sweep * (1. + incline.max(0.) * 0.38) + reach * 76. + brace * (33. + 18. * k),
                    look * reach,
                    if grounded {
                        -k * strength * 12.
                    } else {
                        k * (38. + brace * 35.)
                    },
                ),
                Vec3::ZERO,
                Vec3::ONE,
            );
            self.joint(
                s,
                elbow,
                Vec3::new(12. + run * 48. + reach * 12., 0., -k * 16.),
                Vec3::ZERO,
                Vec3::ONE,
            );
            self.joint(
                s,
                eye_id,
                Vec3::Z * (k * tilt),
                Vec3::ZERO,
                Vec3::new(1., eye * blink, 1.),
            );
        }
        if self.reach > 0.01 {
            self.solve_reach(s, p, id, pos, body_rot);
        }
    }
    fn solve_reach(
        &mut self,
        s: &mut SceneGraph,
        p: &mut PhysicsWorld,
        actor: Id,
        pos: Vec3,
        root: Quat,
    ) -> Option<Vec3> {
        let (target, uuid) = self.target?;
        let n = s.get(target).filter(|n| n.uuid == uuid)?;
        let radius = value(n, "palm_radius", 0.055).clamp(0.01, 0.3);
        let mut chain = [(Id(0), Uuid::nil()); 3];
        for (index, key) in ["RightShoulder", "RightElbow", "RightHand"]
            .iter()
            .enumerate()
        {
            let &(id, u, ..) = self.joints.get(*key)?;
            let node = s.get(id)?;
            if node.uuid != u || (index > 0 && node.parent != Some(chain[index - 1].0)) {
                return None;
            }
            chain[index] = (id, u);
        }
        let current = s.world_matrix(chain[2].0).transform_point3(Vec3::ZERO);
        let start = s.world_matrix(chain[0].0).transform_point3(Vec3::ZERO);
        let face = interaction::surface(s, target, start, true)?;
        let normal = (start - face).try_normalize()?;
        let goal = face + normal * radius;
        let mut desired = current.lerp(goal, self.reach);
        // Keep even the blended, partially extended hand outside the contact plane.
        desired += normal * (radius - (desired - face).dot(normal)).max(0.);
        let delta = desired - start;
        if let Some((fraction, _)) = p.animation_cast(s, actor, start, delta, radius) {
            desired = start + delta * (fraction - 0.002).max(0.);
        }
        let pole = pos + root * Vec3::new(0.7, -0.35, 0.25);
        crate::animation::apply_chain(s, &chain, &mut self.hand_solver, desired, pole)
    }
}
