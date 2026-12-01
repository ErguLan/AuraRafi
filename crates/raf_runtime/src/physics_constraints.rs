//! Extended deterministic joint constraints and the vehicle v1 suspension model.
//!
//! The original [`crate::physics_joints`] solver keeps `Fixed`, `Hinge`,
//! `Slider` and `Ball`. This module solves the extended `JointKind` variants
//! with sequential impulses, bounded iteration counts and best-effort warm
//! starting for hard rows. Springs are applied once per fixed step as a damped
//! force. Vehicles use raycast suspension against the existing broad phase and
//! never require mesh colliders.
use crate::physics::shapes::BoxShape;
use crate::physics::spatial::SpatialIndex;
use crate::physics::{VehicleTerrainHit, VehicleTerrainQuery};
use crate::physics_joints::JointBreak;
use crate::terrain::{TerrainSample, TERRAIN_DEFAULT_FRICTION};
use glam::{Mat3, Quat, Vec3};
use raf_core::scene::joint::{
    JointKind, PhysicsJoint, VehicleConfig, MAX_JOINT_COUNT, MAX_JOINTS_PER_BODY,
    MAX_TIRE_FRICTION, MAX_VEHICLE_WHEELS,
};
use raf_core::scene::vehicle::{
    VehicleControls, VehicleState, MAX_VEHICLE_TELEMETRY,
};
use raf_core::scene::{Aabb, RigidBodyType, SceneGraph, SceneNodeId};
use std::collections::HashMap;
use uuid::Uuid;

const ITERATIONS: usize = 8;
const BIAS: f32 = 0.2;
const MAX_CORRECTION_SPEED: f32 = 10.0;
const MAX_ANGULAR_CORRECTION: f32 = 20.0;
const MIN_EFFECTIVE_MASS: f32 = 1e-8;
const MAX_WARM_IMPULSE: f32 = 1.0e6;
const MAX_SPRING_IMPULSE: f32 = 1.0e7;
const MOTOR_TARGET_GAIN: f32 = 8.0;
const MAX_MOTOR_TARGET_SPEED: f32 = 10.0;

const MAX_VEHICLES: usize = MAX_VEHICLE_TELEMETRY;
const MAX_SUSPENSION_SPEED: f32 = 10.0;
const MAX_SUSPENSION_FORCE: f32 = 1.0e7;
const MAX_ANTI_ROLL_FORCE: f32 = 1.0e7;
const MAX_DRIVE_FORCE: f32 = 1.0e7;
const MAX_TIRE_IMPULSE: f32 = 1.0e7;
const MAX_RAY_CANDIDATES: usize = 4096;

/// One suspension ray may issue one terrain raycast plus one material sample.
const MAX_TERRAIN_QUERIES_PER_WHEEL: usize = 2;
/// Upper bound for one vehicle, independent of its wheel count.
const MAX_TERRAIN_QUERIES_PER_VEHICLE: usize =
    MAX_VEHICLE_WHEELS * MAX_TERRAIN_QUERIES_PER_WHEEL;
/// Global terrain-query budget per fixed tick. At most 32 vehicles with eight
/// wheels each receive terrain queries; the remainder keeps the AABB fallback.
const MAX_TERRAIN_QUERIES_PER_TICK: usize = MAX_TERRAIN_QUERIES_PER_VEHICLE * 32;
const MIN_TERRAIN_UP: f32 = 0.25;
const MIN_SUPPORT_DOT: f32 = 0.25;
const MIN_LOAD_FACTOR: f32 = 0.1;
const MAX_LOAD_FACTOR: f32 = 2.0;
const MAX_LOAD_SHIFT: f32 = 0.9;
const MAX_LATERAL_ACCEL: f32 = 40.0;
const MAX_LONG_ACCEL: f32 = 40.0;
const MAX_TIRE_NORMAL_FORCE: f32 = 1.0e7;
const LOW_SPEED_REFERENCE: f32 = 1.0;
const REVERSE_ENGAGE_BRAKE: f32 = 0.5;
const REVERSE_ENGAGE_THROTTLE: f32 = 0.05;
const REVERSE_ENGAGE_SPEED: f32 = 0.5;
const REVERSE_EXIT_THROTTLE: f32 = 0.1;
const REVERSE_EXIT_BRAKE: f32 = 0.05;

/// Summary for HUD, tests and editor telemetry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleStepReport {
    pub grounded_wheels: usize,
    pub max_compression: f32,
    pub suspension_force: f32,
    pub drive_force: f32,
    pub steering: f32,
    pub engine_rpm: f32,
    pub gear: usize,
    /// Automatic reverse state for HUD/telemetry.
    pub reverse: bool,
    pub speed: f32,
    pub forward_speed: f32,
    /// Wheels whose closest support came from terrain rather than an AABB.
    pub terrain_contacts: usize,
    /// Terrain queries consumed by this step, bounded per wheel and per tick.
    pub terrain_queries: usize,
    /// Largest bounded load-transfer factor used by a grounded wheel.
    pub max_load_factor: f32,
    /// Largest normalized lateral/longitudinal slip used by this step.
    pub max_slip_ratio: f32,
}

#[derive(Default)]
pub(crate) struct ConstraintSolver {
    ids: HashMap<Uuid, SceneNodeId>,
    constraints: Vec<Constraint>,
    broken: HashMap<(Uuid, Uuid, usize), PhysicsJoint>,
    warm: HashMap<(Uuid, Uuid, usize), WarmStart>,
    pub(crate) breaks: Vec<JointBreak>,
    vehicles: Vec<VehicleRuntime>,
    ray_candidates: Vec<SceneNodeId>,
    /// Terrain samples are valid only inside the tick opened by
    /// begin_vehicle_tick, or inside one direct step_vehicle call.
    terrain_cache: TerrainTickCache,
    /// Mass properties are constant during one fixed solve. The cache is
    /// rebuilt per step and reused by every solver iteration.
    mass_cache: HashMap<Uuid, MassProperties>,
}

#[derive(Clone, Copy)]
struct MassProperties {
    center: Vec3,
    inverse_mass: f32,
    inverse_inertia: Mat3,
}

#[derive(Clone)]
struct Constraint {
    owner: SceneNodeId,
    target: SceneNodeId,
    index: usize,
    owner_uuid: Uuid,
    joint: PhysicsJoint,
    warm_linear: Vec3,
    warm_angular: Vec3,
    accum: Accum,
    broken: bool,
}

#[derive(Clone, Copy, Default)]
struct Accum {
    linear: Vec3,
    angular: Vec3,
    motor: f32,
    spring_applied: bool,
}

#[derive(Clone)]
struct WarmStart {
    joint: PhysicsJoint,
    linear: Vec3,
    angular: Vec3,
}

struct Endpoint {
    anchor: Vec3,
    arm: Vec3,
    orientation: Quat,
    linear: Vec3,
    angular: Vec3,
    inv_mass: f32,
    inv_inertia: Mat3,
    linear_mask: Vec3,
}

impl Endpoint {
    fn new(
        scene: &SceneGraph,
        id: SceneNodeId,
        local_anchor: Vec3,
        mass: MassProperties,
    ) -> Self {
        let node = scene.get(id).unwrap();
        let matrix = scene.world_matrix(id);
        let (_, orientation, _) = matrix.to_scale_rotation_translation();
        let orientation = orientation.normalize();
        let anchor = matrix.transform_point3(local_anchor);
        let body = &node.rigid_body;
        let moving = body.enabled && body.body_type != RigidBodyType::Static;
        let linear_mask = axis_mask(body.translation_locks);
        Self {
            anchor,
            arm: anchor - mass.center,
            orientation,
            inv_mass: mass.inverse_mass,
            inv_inertia: mass.inverse_inertia,
            linear_mask,
            linear: if moving {
                node.rigid_body.velocity
            } else {
                Vec3::ZERO
            },
            angular: if moving {
                node.rigid_body.angular_velocity
            } else {
                Vec3::ZERO
            },
        }
    }

    fn velocity(&self) -> Vec3 {
        self.linear + self.angular.cross(self.arm)
    }
}

fn mass_properties(scene: &SceneGraph, id: SceneNodeId) -> MassProperties {
    let Some(node) = scene.get(id) else {
        return MassProperties {
            center: Vec3::ZERO,
            inverse_mass: 0.0,
            inverse_inertia: Mat3::ZERO,
        };
    };
    let body = &node.rigid_body;
    let dynamic =
        body.enabled && body.body_type == RigidBodyType::Dynamic && !body.is_character;
    if !dynamic || !body.mass.is_finite() || body.mass <= 0.0 {
        return MassProperties {
            center: scene.world_matrix(id).w_axis.truncate(),
            inverse_mass: 0.0,
            inverse_inertia: Mat3::ZERO,
        };
    }
    let origin = scene.world_matrix(id).w_axis.truncate();
    let (center, tensor) = crate::physics_dynamics::mass_properties(scene, id, body.mass, origin);
    let angular_mask = Mat3::from_diagonal(axis_mask(body.rotation_locks));
    MassProperties {
        center,
        inverse_mass: body.mass.recip(),
        inverse_inertia: angular_mask * tensor * angular_mask,
    }
}

fn cached_mass(
    scene: &SceneGraph,
    cache: &HashMap<Uuid, MassProperties>,
    id: SceneNodeId,
) -> MassProperties {
    scene
        .get(id)
        .and_then(|node| cache.get(&node.uuid))
        .copied()
        .unwrap_or_else(|| mass_properties(scene, id))
}

impl ConstraintSolver {
    pub fn clear_breaks(&mut self) {
        self.breaks.clear();
    }

    pub fn solve(&mut self, scene: &mut SceneGraph, dt: f32) -> Result<(), String> {
        self.breaks.clear();
        self.constraints.clear();
        if !dt.is_finite() || dt <= 0.0 {
            return Err("Constraint timestep must be finite and positive".into());
        }
        let has_extended = scene.iter().any(|(id, node)| {
            scene.is_valid_node(id)
                && node
                    .physics_joints
                    .iter()
                    .any(|joint| joint.kind.uses_extended_solver())
        });
        if !has_extended {
            self.broken.clear();
            self.warm.clear();
            return Ok(());
        }
        self.ids.clear();
        for (id, node) in scene.iter().filter(|(id, _)| scene.is_valid_node(*id)) {
            self.ids.insert(node.uuid, id);
        }
        let mut total = 0usize;
        for (owner, node) in scene.iter().filter(|(id, _)| scene.is_valid_node(*id)) {
            total += node.physics_joints.len();
            if total > MAX_JOINT_COUNT {
                return Err("Physics joint budget exceeded".into());
            }
            if node.physics_joints.len() > MAX_JOINTS_PER_BODY {
                return Err(format!(
                    "{}: physics joint count exceeds the per-body budget",
                    node.name
                ));
            }
            for (index, joint) in node.physics_joints.iter().enumerate() {
                if !joint.kind.uses_extended_solver() {
                    continue;
                }
                if let Some(error) = joint.validation_error() {
                    return Err(format!("Invalid physics joint on {}: {error}", node.name));
                }
                let Some(&target) = self.ids.get(&joint.target) else {
                    continue;
                };
                if target == owner {
                    return Err(format!("Physics joint on {} references itself", node.uuid));
                }
                let key = (node.uuid, joint.target, index);
                let is_broken = self.broken.get(&key).is_some_and(|broken| broken == joint);
                let warm = if is_broken || !warm_capable(joint.kind) {
                    None
                } else {
                    self.warm
                        .get(&key)
                        .filter(|cached| cached.joint == *joint)
                        .cloned()
                };
                let (warm_linear, warm_angular) = warm
                    .map(|cached| (cached.linear, cached.angular))
                    .unwrap_or((Vec3::ZERO, Vec3::ZERO));
                if warm_linear.length_squared() + warm_angular.length_squared()
                    > MAX_WARM_IMPULSE * MAX_WARM_IMPULSE
                {
                    self.constraints.push(Constraint {
                        owner,
                        target,
                        index,
                        owner_uuid: node.uuid,
                        joint: joint.clone(),
                        warm_linear: Vec3::ZERO,
                        warm_angular: Vec3::ZERO,
                        accum: Accum::default(),
                        broken: is_broken,
                    });
                } else {
                    self.constraints.push(Constraint {
                        owner,
                        target,
                        index,
                        owner_uuid: node.uuid,
                        joint: joint.clone(),
                        warm_linear,
                        warm_angular,
                        accum: Accum {
                            linear: warm_linear,
                            angular: warm_angular,
                            ..Accum::default()
                        },
                        broken: is_broken,
                    });
                }
            }
        }
        if self.constraints.len() > MAX_JOINT_COUNT {
            return Err("Physics constraint budget exceeded".into());
        }
        let ids = &self.ids;
        self.broken.retain(|&(owner, target, index), broken| {
            ids.get(&owner)
                .and_then(|&id| scene.get(id))
                .and_then(|node| node.physics_joints.get(index))
                .is_some_and(|joint| {
                    joint.target == target && joint == broken && joint.kind.uses_extended_solver()
                })
        });

        // Mass properties do not change while impulses are solved. Compute
        // them once per body and reuse the cache in every iteration.
        self.mass_cache.clear();
        for constraint in &self.constraints {
            for id in [constraint.owner, constraint.target] {
                let Some(uuid) = scene.get(id).map(|node| node.uuid) else {
                    continue;
                };
                self.mass_cache
                    .entry(uuid)
                    .or_insert_with(|| mass_properties(scene, id));
            }
        }
        // Warm start hard rows. Soft spring/rope rows start clean every step.
        for constraint in &self.constraints {
            if constraint.broken
                || (constraint.warm_linear == Vec3::ZERO
                    && constraint.warm_angular == Vec3::ZERO)
            {
                continue;
            }
            let a = Endpoint::new(
                scene,
                constraint.owner,
                constraint.joint.local_anchor,
                cached_mass(scene, &self.mass_cache, constraint.owner),
            );
            let b = Endpoint::new(
                scene,
                constraint.target,
                constraint.joint.target_anchor,
                cached_mass(scene, &self.mass_cache, constraint.target),
            );
            apply(
                scene,
                constraint.owner,
                &a,
                constraint.warm_linear,
                constraint.warm_angular,
            );
            apply(
                scene,
                constraint.target,
                &b,
                -constraint.warm_linear,
                -constraint.warm_angular,
            );
        }

        let mut pending_breaks = Vec::new();
        for _ in 0..ITERATIONS {
            for index in 0..self.constraints.len() {
                if self.constraints[index].broken {
                    continue;
                }
                let (owner, target) = (
                    self.constraints[index].owner,
                    self.constraints[index].target,
                );
                let (anchor_a, anchor_b) = {
                    let joint = &self.constraints[index].joint;
                    (joint.local_anchor, joint.target_anchor)
                };
                let a = Endpoint::new(
                    scene,
                    owner,
                    anchor_a,
                    cached_mass(scene, &self.mass_cache, owner),
                );
                let b = Endpoint::new(
                    scene,
                    target,
                    anchor_b,
                    cached_mass(scene, &self.mass_cache, target),
                );
                if a.inv_mass + b.inv_mass == 0.0 {
                    continue;
                }
                let constraint = &mut self.constraints[index];
                let mut accum = constraint.accum;
                let (linear, angular) =
                    solve_extended(&constraint.joint, &mut accum, &a, &b, dt);
                constraint.accum = accum;
                if !linear.is_finite() || !angular.is_finite() {
                    return Err(format!(
                        "Non-finite physics constraint impulse on {}",
                        constraint.owner_uuid
                    ));
                }
                let step_linear = accum.linear - constraint.warm_linear;
                let step_angular = accum.angular - constraint.warm_angular;
                let impulse = step_linear.length().max(step_angular.length());
                if exceeds_break_threshold(&constraint.joint, impulse, dt) {
                    constraint.broken = true;
                    constraint.accum = Accum::default();
                    pending_breaks.push(JointBreak {
                        owner: constraint.owner_uuid,
                        target: constraint.joint.target,
                        index: constraint.index,
                        impulse,
                    });
                    continue;
                }
                apply(scene, owner, &a, linear, angular);
                apply(scene, target, &b, -linear, -angular);
            }
        }

        self.breaks.extend(pending_breaks);
        for constraint in &self.constraints {
            if constraint.broken {
                self.broken
                    .insert((constraint.owner_uuid, constraint.joint.target, constraint.index), constraint.joint.clone());
            }
        }
        self.warm.clear();
        for constraint in &self.constraints {
            if constraint.broken || !warm_capable(constraint.joint.kind) {
                continue;
            }
            self.warm.insert(
                (
                    constraint.owner_uuid,
                    constraint.joint.target,
                    constraint.index,
                ),
                WarmStart {
                    joint: constraint.joint.clone(),
                    linear: constraint.accum.linear,
                    angular: constraint.accum.angular,
                },
            );
        }
        Ok(())
    }

    /// Opens one fixed vehicle tick.
    ///
    /// Clears the bounded terrain sample cache and query counters. Call this
    /// once per fixed tick before stepping scene-authored vehicles.
    pub fn begin_vehicle_tick(&mut self) {
        self.terrain_cache.begin_tick();
    }

    /// Step one vehicle. The host owns the fixed-step loop; call this once per
    /// tick for every authored vehicle. Suspension and tire impulses are applied
    /// directly to the body, so the next PhysicsWorld::step integrates them.
    ///
    /// AABB suspension always runs as the fallback broad phase. When a terrain
    /// surface is supplied, each wheel also raycasts the resident heightfield;
    /// the closest valid support wins and terrain material friction replaces
    /// the default tire-only friction.
    pub fn step_vehicle(
        &mut self,
        scene: &mut SceneGraph,
        body: SceneNodeId,
        config: &VehicleConfig,
        spatial: &SpatialIndex,
        controls: VehicleControls,
        dt: f32,
        gravity: Vec3,
        terrain: Option<&dyn VehicleTerrainQuery>,
        new_tick: bool,
    ) -> Result<VehicleStepReport, String> {
        if new_tick {
            self.terrain_cache.begin_tick();
        }
        let terrain_queries_start = self.terrain_cache.queries();
        if !dt.is_finite() || dt <= 0.0 {
            return Err("Vehicle timestep must be finite and positive".into());
        }
        if !gravity.is_finite() {
            return Err("Vehicle gravity must be finite".into());
        }
        config
            .validate()
            .map_err(|error| format!("Invalid vehicle config: {error}"))?;
        let (uuid, node_mass, origin, rotation) = {
            let node = scene.get(body).ok_or("Vehicle body disappeared")?;
            if !node.rigid_body.enabled
                || node.rigid_body.body_type != RigidBodyType::Dynamic
                || node.rigid_body.is_character
            {
                return Err("Vehicle body must be an enabled dynamic rigid body".into());
            }
            if !node.rigid_body.velocity.is_finite()
                || !node.rigid_body.angular_velocity.is_finite()
                || !node.rigid_body.mass.is_finite()
                || node.rigid_body.mass <= 0.0
            {
                return Err("Vehicle body has invalid mass or velocity".into());
            }
            let matrix = scene.world_matrix(body);
            let (scale, rotation, origin) = matrix.to_scale_rotation_translation();
            if !scale.is_finite() || !rotation.is_finite() || !origin.is_finite() {
                return Err("Vehicle body transform is non-finite".into());
            }
            (node.uuid, node.rigid_body.mass, origin, rotation.normalize())
        };
        let existing = self.vehicles.iter().position(|runtime| runtime.uuid == uuid);
        let runtime = match existing {
            Some(index) => index,
            None => {
                if self.vehicles.len() >= MAX_VEHICLES {
                    self.vehicles.retain(|runtime| {
                        scene.iter().any(|(id, node)| {
                            scene.is_valid_node(id) && node.uuid == runtime.uuid
                        })
                    });
                    if self.vehicles.len() >= MAX_VEHICLES {
                        return Err("Vehicle simulation budget exceeded".into());
                    }
                }
                self.vehicles.push(VehicleRuntime {
                    uuid,
                    state: VehicleState::default(),
                });
                self.vehicles.len() - 1
            }
        };
        let mut state = self.vehicles[runtime].state;
        if state.wheel_count != config.wheels.len() {
            state.wheel_count = config.wheels.len();
            state.wheel_compression = [0.0; MAX_VEHICLE_WHEELS];
            state.wheel_grounded = [false; MAX_VEHICLE_WHEELS];
            state.wheel_angular_velocity = [0.0; MAX_VEHICLE_WHEELS];
            state.suspension_force = [0.0; MAX_VEHICLE_WHEELS];
            state.wheel_normal_force = [0.0; MAX_VEHICLE_WHEELS];
        }
        let up = (-gravity)
            .try_normalize()
            .unwrap_or_else(|| rotation * Vec3::Y)
            .normalize_or(Vec3::Y);
        let mut forward = rotation * Vec3::Z;
        forward -= up * forward.dot(up);
        let forward = forward.try_normalize().unwrap_or_else(|| {
            let fallback = rotation * Vec3::X;
            (fallback - up * fallback.dot(up)).normalize_or(Vec3::X)
        });
        // RigidBody.mass is the only mass source. The inertia tensor is derived
        // from that mass and the authored body/wheel geometry.
        let (center, mut inv_inertia) =
            crate::physics_dynamics::mass_properties(scene, body, node_mass, origin);
        if inv_inertia.determinant().abs() > 1e-12 && inv_inertia.is_finite() {
            let locks = Mat3::from_diagonal(axis_mask(
                scene
                    .get(body)
                    .map(|node| node.rigid_body.rotation_locks)
                    .unwrap_or([false; 3]),
            ));
            inv_inertia = locks * inv_inertia * locks;
        } else {
            let inertia = node_mass
                * (config.wheelbase * config.wheelbase + config.track * config.track).max(0.25)
                / 12.0;
            inv_inertia = Mat3::from_diagonal(Vec3::splat(1.0 / inertia.max(1e-4)));
        }
        let inv_mass = 1.0 / node_mass;
        let matrix = scene.world_matrix(body);
        let (body_velocity, body_angular_velocity) = scene
            .get(body)
            .map(|node| (node.rigid_body.velocity, node.rigid_body.angular_velocity))
            .ok_or("Vehicle body disappeared")?;
        let initial_forward_speed = body_velocity.dot(forward);

        let throttle = sanitize_unit(controls.throttle);
        let brake_input = sanitize_unit(controls.brake);
        let handbrake = sanitize_unit(controls.handbrake);
        let steer_input = controls.steer.clamp(-1.0, 1.0);
        let steer_target = if steer_input.is_finite() {
            steer_input * config.max_steer_angle
        } else {
            0.0
        };
        state.steering = move_towards(
            state.steering,
            steer_target,
            config.steer_speed * dt,
        );

        // Reverse is automatic and driven only by the generic brake input:
        // holding the service brake at a standstill engages it, throttle (or
        // releasing the brake) leaves it. There is no hidden reverse key.
        let mut reverse = state.reverse;
        if reverse {
            if throttle > REVERSE_EXIT_THROTTLE || brake_input < REVERSE_EXIT_BRAKE {
                reverse = false;
                state.gear = 0;
            }
        } else if brake_input >= REVERSE_ENGAGE_BRAKE
            && throttle <= REVERSE_ENGAGE_THROTTLE
            && initial_forward_speed <= REVERSE_ENGAGE_SPEED
        {
            reverse = true;
            state.gear = 0;
        }
        state.reverse = reverse;
        let reverse_input = if reverse { brake_input } else { 0.0 };
        let service_brake = if reverse { 0.0 } else { brake_input };

        let mut samples = [WheelSample::default(); MAX_VEHICLE_WHEELS];
        let mut terrain_contacts = 0usize;
        for index in 0..config.wheels.len() {
            let wheel = &config.wheels[index];
            let mount = matrix.transform_point3(wheel.local_position);
            let max_ray = wheel.suspension_rest_length + wheel.radius;
            let mut wheel_queries = 0usize;
            let aabb_hit = raycast_ground(
                scene,
                body,
                spatial,
                &mut self.ray_candidates,
                mount,
                -up,
                max_ray,
                up,
            );
            let terrain_hit = if let Some(terrain) = terrain {
                if up.y >= MIN_TERRAIN_UP {
                    let raw = self.terrain_cache.raycast_wheel(
                        terrain,
                        mount,
                        -up,
                        max_ray,
                        &mut wheel_queries,
                    );
                    raw.and_then(|hit| {
                        if hit.normal.dot(up) < MIN_SUPPORT_DOT {
                            return None;
                        }
                        let friction = self
                            .terrain_cache
                            .sample_wheel(terrain, hit.point.x, hit.point.z, &mut wheel_queries)
                            .map(|sample| sample.layer_friction)
                            .filter(|friction| friction.is_finite())
                            .unwrap_or(TERRAIN_DEFAULT_FRICTION);
                        Some(GroundHit {
                            distance: hit.distance_m,
                            point: hit.point,
                            normal: hit.normal,
                            friction,
                            terrain: true,
                        })
                    })
                } else {
                    None
                }
            } else {
                None
            };
            let hit = closest_support(aabb_hit, terrain_hit, up);
            let (compression, grounded, contact, normal, surface_friction, is_terrain) = match hit {
                Some(hit) => {
                    let compression = (wheel.suspension_rest_length + wheel.radius - hit.distance)
                        .clamp(0.0, wheel.suspension_travel);
                    (
                        compression,
                        true,
                        Some(hit.point),
                        hit.normal,
                        hit.friction,
                        hit.terrain,
                    )
                }
                None => (0.0, false, None, up, 1.0, false),
            };
            if is_terrain {
                terrain_contacts += 1;
            }
            let compression_speed = ((compression - state.wheel_compression[index]) / dt)
                .clamp(-MAX_SUSPENSION_SPEED, MAX_SUSPENSION_SPEED);
            let max_force = (wheel.suspension_stiffness * wheel.suspension_travel
                + wheel.suspension_damping * MAX_SUSPENSION_SPEED)
                .clamp(0.0, MAX_SUSPENSION_FORCE);
            let suspension_force = if grounded {
                (wheel.suspension_stiffness * compression
                    + wheel.suspension_damping * compression_speed)
                    .clamp(0.0, max_force)
            } else {
                0.0
            };
            let steered = if wheel.steer {
                Quat::from_axis_angle(up, state.steering) * forward
            } else {
                forward
            };
            let wheel_forward = steered - normal * steered.dot(normal);
            let wheel_forward = wheel_forward.try_normalize().unwrap_or(forward);
            let wheel_right = normal.cross(wheel_forward).normalize_or(Vec3::X);
            samples[index] = WheelSample {
                mount,
                contact,
                normal,
                compression,
                suspension_force,
                grounded,
                forward: wheel_forward,
                right: wheel_right,
                surface_friction,
                terrain: is_terrain,
            };
        }

        let drive_wheels = config.wheels.iter().filter(|wheel| wheel.drive).count();
        let drive_count = drive_wheels.max(1) as f32;
        let drive_radius = config
            .wheels
            .iter()
            .filter(|wheel| wheel.drive)
            .map(|wheel| wheel.radius)
            .sum::<f32>()
            / drive_count;
        let mut drive_speed = 0.0;
        let mut drive_grounded = 0usize;
        for index in 0..config.wheels.len() {
            if !config.wheels[index].drive || !samples[index].grounded {
                continue;
            }
            let Some(contact) = samples[index].contact else {
                continue;
            };
            let node = scene.get(body).ok_or("Vehicle body disappeared")?;
            let velocity = node.rigid_body.velocity
                + node.rigid_body.angular_velocity.cross(contact - center);
            drive_speed += velocity.dot(samples[index].forward);
            drive_grounded += 1;
        }
        if drive_grounded > 0 {
            drive_speed /= drive_grounded as f32;
        }
        let rpm_for = |ratio: f32| {
            let wheel_speed = drive_speed.abs() / drive_radius.max(0.01);
            (wheel_speed * ratio * config.final_drive * 60.0 / std::f32::consts::TAU)
                .clamp(config.idle_rpm, config.max_engine_rpm)
        };
        let rpm = if reverse {
            rpm_for(config.reverse_ratio)
        } else {
            let gear_index = state.gear.min(config.gears.len().saturating_sub(1));
            let current = rpm_for(config.gears[gear_index]);
            if state.gear + 1 < config.gears.len() && current > config.max_engine_rpm * 0.92 {
                state.gear += 1;
            } else if state.gear > 0 && current < config.idle_rpm * 1.6 {
                state.gear -= 1;
            }
            rpm_for(config.gears[state.gear.min(config.gears.len().saturating_sub(1))])
        };
        let gear_ratio = if reverse {
            config.reverse_ratio
        } else {
            config.gears[state.gear.min(config.gears.len().saturating_sub(1))]
        };
        let reverse_factor = if reverse {
            (1.0 - (-initial_forward_speed).max(0.0) / config.reverse_max_speed)
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let engine_torque = config.torque_at_rpm(rpm)
            * if reverse {
                reverse_input * reverse_factor
            } else {
                throttle
            };
        let axle_torque = engine_torque * gear_ratio * config.final_drive
            / drive_count
            * if reverse { -1.0 } else { 1.0 };
        state.engine_rpm = rpm;

        // Bounded weight transfer. Lateral acceleration comes from the measured
        // yaw rate and forward speed; longitudinal acceleration comes from the
        // previous tick's forward speed. Both shifts are clamped so no wheel
        // receives an unbounded normal load.
        let long_accel = ((initial_forward_speed - state.forward_speed) / dt)
            .clamp(-MAX_LONG_ACCEL, MAX_LONG_ACCEL);
        let yaw_rate = body_angular_velocity.dot(up);
        let lateral_accel = (yaw_rate * initial_forward_speed)
            .clamp(-MAX_LATERAL_ACCEL, MAX_LATERAL_ACCEL);
        let track = config.track.max(0.1);
        let wheelbase = config.wheelbase.max(0.1);
        let lateral_shift = ((lateral_accel * config.center_of_mass_height / track)
            * config.tire_load_transfer)
            .clamp(-MAX_LOAD_SHIFT, MAX_LOAD_SHIFT);
        let longitudinal_shift = ((long_accel * config.center_of_mass_height / wheelbase)
            * config.tire_load_transfer)
            .clamp(-MAX_LOAD_SHIFT, MAX_LOAD_SHIFT);

        let mut total_suspension_force = 0.0;
        let mut total_drive_force = 0.0;
        let mut grounded_wheels = 0usize;
        let mut max_compression = 0.0f32;
        let mut max_load_factor = 0.0f32;
        let mut max_slip_ratio = 0.0f32;
        for index in 0..config.wheels.len() {
            let wheel = &config.wheels[index];
            let sample = samples[index];
            state.wheel_compression[index] = sample.compression;
            state.wheel_grounded[index] = sample.grounded;
            state.suspension_force[index] = sample.suspension_force;
            total_suspension_force += sample.suspension_force;
            max_compression = max_compression.max(sample.compression);
            if sample.grounded {
                grounded_wheels += 1;
            }
            let load_factor = if sample.grounded {
                let side = wheel.local_position.x.signum();
                let front = wheel.local_position.z.signum();
                (1.0 - side * lateral_shift - front * longitudinal_shift)
                    .clamp(MIN_LOAD_FACTOR, MAX_LOAD_FACTOR)
            } else {
                0.0
            };
            let normal_force = (sample.suspension_force * load_factor)
                .clamp(0.0, MAX_TIRE_NORMAL_FORCE);
            state.wheel_normal_force[index] = normal_force;
            max_load_factor = max_load_factor.max(load_factor);
            let Some(contact) = sample.contact else {
                continue;
            };
            let node = scene.get(body).ok_or("Vehicle body disappeared")?;
            let velocity = node.rigid_body.velocity
                + node.rigid_body.angular_velocity.cross(contact - center);
            let longitudinal = velocity.dot(sample.forward);
            let lateral = velocity.dot(sample.right);
            if sample.suspension_force > 0.0 {
                let impulse = sample.normal * (sample.suspension_force * dt);
                apply_vehicle_impulse(
                    scene,
                    body,
                    center,
                    inv_mass,
                    inv_inertia,
                    contact,
                    impulse,
                );
            }
            let surface_friction = sample.surface_friction.clamp(0.0, MAX_TIRE_FRICTION);
            let effective_friction = if sample.terrain {
                (wheel.tire_friction * surface_friction)
                    .sqrt()
                    .clamp(0.0, MAX_TIRE_FRICTION)
            } else {
                wheel.tire_friction.clamp(0.0, MAX_TIRE_FRICTION)
            };
            let grip_force = effective_friction * normal_force;
            let grip_impulse = (grip_force * dt).clamp(0.0, MAX_TIRE_IMPULSE);

            // Simple slip-angle curve: linear until the authored peak angle,
            // then a bounded falloff. The force is capped by the impulse that
            // would cancel the current lateral speed, which keeps 60 Hz stable.
            let slip_angle = lateral.atan2(longitudinal.abs().max(LOW_SPEED_REFERENCE));
            let normalized_slip = slip_angle.abs() / config.tire_peak_slip_angle.max(1.0e-3);
            let lateral_curve = tire_curve(normalized_slip, config.tire_slip_falloff);
            let lateral_mass = contact_denominator(
                inv_mass,
                inv_inertia,
                contact - center,
                sample.right,
            );
            let cancel_impulse = if lateral_mass > MIN_EFFECTIVE_MASS {
                lateral.abs() / lateral_mass
            } else {
                0.0
            };
            let lateral_impulse = -lateral.signum()
                * (grip_force * lateral_curve * dt)
                    .min(cancel_impulse)
                    .min(MAX_TIRE_IMPULSE);
            let drive_force = if wheel.drive && sample.grounded {
                (axle_torque / wheel.radius.max(0.01)).clamp(-MAX_DRIVE_FORCE, MAX_DRIVE_FORCE)
            } else {
                0.0
            };
            let brake_torque = if wheel.brake {
                config.brake_torque * service_brake
            } else {
                0.0
            } + config.handbrake_torque * handbrake;
            let brake_force = if brake_torque > 0.0 {
                let direction = if longitudinal.abs() > 1.0e-4 {
                    longitudinal.signum()
                } else {
                    0.0
                };
                (brake_torque / wheel.radius.max(0.01)) * direction
            } else {
                0.0
            };
            // Longitudinal slip is expressed as the demanded force relative to
            // the available grip. Below the peak it is exactly the authored
            // drive/brake force, preserving braking behavior; above it the
            // curve saturates and sheds a bounded fraction of grip.
            let longitudinal_demand = drive_force - brake_force;
            let longitudinal_slip = if grip_force > 1.0e-3 {
                longitudinal_demand.abs() / grip_force
            } else {
                0.0
            };
            max_slip_ratio = max_slip_ratio.max(normalized_slip).max(longitudinal_slip);
            let longitudinal_force = tire_force(
                longitudinal_demand,
                grip_force,
                config.tire_slip_falloff,
            );
            let longitudinal_impulse = (longitudinal_force * dt)
                .clamp(-MAX_TIRE_IMPULSE, MAX_TIRE_IMPULSE);
            let mut impulse = sample.forward * longitudinal_impulse
                + sample.right * lateral_impulse;
            let length = impulse.length();
            if length > grip_impulse && length > 0.0 {
                impulse *= grip_impulse / length;
            }
            if impulse.length_squared() > 1.0e-16 {
                apply_vehicle_impulse(
                    scene,
                    body,
                    center,
                    inv_mass,
                    inv_inertia,
                    contact,
                    impulse,
                );
            }
            total_drive_force += drive_force;
            state.wheel_angular_velocity[index] = longitudinal / wheel.radius.max(0.01);
        }

        // Anti-roll bars pair left/right wheels on the same axle. The solver is
        // deliberately conservative: only grounded wheels participate, and the
        // force follows the average local support normal.
        for left in 0..config.wheels.len() {
            for right in (left + 1)..config.wheels.len() {
                let a = &config.wheels[left];
                let b = &config.wheels[right];
                if !samples[left].grounded || !samples[right].grounded {
                    continue;
                }
                if a.local_position.x.signum() == b.local_position.x.signum() {
                    continue;
                }
                if (a.local_position.z - b.local_position.z).abs()
                    > (config.wheelbase * 0.25).max(0.25)
                {
                    continue;
                }
                let coefficient = (a.anti_roll + b.anti_roll) * 0.5;
                if coefficient <= 0.0 || !coefficient.is_finite() {
                    continue;
                }
                let delta = samples[left].compression - samples[right].compression;
                let force = (coefficient * delta).clamp(-MAX_ANTI_ROLL_FORCE, MAX_ANTI_ROLL_FORCE);
                if force.abs() <= 1.0e-4 {
                    continue;
                }
                let direction = (samples[left].normal + samples[right].normal)
                    .try_normalize()
                    .unwrap_or(up);
                apply_vehicle_impulse(
                    scene,
                    body,
                    center,
                    inv_mass,
                    inv_inertia,
                    samples[left].mount,
                    direction * (force * dt),
                );
                apply_vehicle_impulse(
                    scene,
                    body,
                    center,
                    inv_mass,
                    inv_inertia,
                    samples[right].mount,
                    direction * (-force * dt),
                );
            }
        }

        if let Some(velocity) = scene.get(body).map(|node| node.rigid_body.velocity) {
            state.speed = velocity.length();
            state.forward_speed = velocity.dot(forward);
        }
        let terrain_queries = self
            .terrain_cache
            .queries()
            .saturating_sub(terrain_queries_start);
        self.vehicles[runtime].state = state;
        Ok(VehicleStepReport {
            grounded_wheels,
            max_compression,
            suspension_force: total_suspension_force,
            drive_force: total_drive_force,
            steering: state.steering,
            engine_rpm: state.engine_rpm,
            gear: state.gear,
            reverse: state.reverse,
            speed: state.speed,
            forward_speed: state.forward_speed,
            terrain_contacts,
            terrain_queries,
            max_load_factor,
            max_slip_ratio,
        })
    }

    pub fn vehicle_state(&self, body: Uuid) -> Option<&VehicleState> {
        self.vehicles
            .iter()
            .find(|runtime| runtime.uuid == body)
            .map(|runtime| &runtime.state)
    }

    /// Clears retained gear/steering/suspension state for one body.
    pub fn reset_vehicle(&mut self, body: Uuid) -> bool {
        let before = self.vehicles.len();
        self.vehicles.retain(|runtime| runtime.uuid != body);
        self.vehicles.len() != before
    }
}

struct VehicleRuntime {
    uuid: Uuid,
    state: VehicleState,
}

#[derive(Clone, Copy)]
struct WheelSample {
    mount: Vec3,
    contact: Option<Vec3>,
    normal: Vec3,
    compression: f32,
    suspension_force: f32,
    grounded: bool,
    forward: Vec3,
    right: Vec3,
    surface_friction: f32,
    terrain: bool,
}

impl Default for WheelSample {
    fn default() -> Self {
        Self {
            mount: Vec3::ZERO,
            contact: None,
            normal: Vec3::Y,
            compression: 0.0,
            suspension_force: 0.0,
            grounded: false,
            forward: Vec3::Z,
            right: Vec3::X,
            surface_friction: 1.0,
            terrain: false,
        }
    }
}

struct GroundHit {
    distance: f32,
    point: Vec3,
    normal: Vec3,
    friction: f32,
    terrain: bool,
}

/// Tick-scoped terrain cache and budget.
///
/// Samples are keyed by exact world XZ bits, so two vehicles or wheels at the
/// same point share one query without any positional approximation. The map is
/// never iterated, keeping force application deterministic. Cleared by
/// begin_vehicle_tick and by every standalone step_vehicle call.
#[derive(Default)]
struct TerrainTickCache {
    samples: HashMap<(u32, u32), Option<TerrainSample>>,
    queries: usize,
}

impl TerrainTickCache {
    fn begin_tick(&mut self) {
        self.samples.clear();
        self.queries = 0;
    }

    fn queries(&self) -> usize {
        self.queries
    }

    fn raycast_wheel(
        &mut self,
        terrain: &dyn VehicleTerrainQuery,
        origin: Vec3,
        direction: Vec3,
        max_distance: f32,
        wheel_queries: &mut usize,
    ) -> Option<VehicleTerrainHit> {
        if *wheel_queries >= MAX_TERRAIN_QUERIES_PER_WHEEL
            || self.queries >= MAX_TERRAIN_QUERIES_PER_TICK
        {
            return None;
        }
        *wheel_queries += 1;
        self.queries += 1;
        terrain.raycast_surface(origin, direction, max_distance)
    }

    fn sample_wheel(
        &mut self,
        terrain: &dyn VehicleTerrainQuery,
        x: f32,
        z: f32,
        wheel_queries: &mut usize,
    ) -> Option<TerrainSample> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let key = (x.to_bits(), z.to_bits());
        if let Some(cached) = self.samples.get(&key) {
            return cached.clone();
        }
        if *wheel_queries >= MAX_TERRAIN_QUERIES_PER_WHEEL
            || self.queries >= MAX_TERRAIN_QUERIES_PER_TICK
        {
            return None;
        }
        *wheel_queries += 1;
        self.queries += 1;
        let sample = terrain.sample_at(x, z);
        self.samples.insert(key, sample.clone());
        sample
    }
}

/// Closest valid support. Terrain wins exact ties because it carries material
/// friction; an invalid or more distant terrain hit leaves the AABB fallback.
fn closest_support(
    aabb: Option<GroundHit>,
    terrain: Option<GroundHit>,
    up: Vec3,
) -> Option<GroundHit> {
    let valid = |hit: &GroundHit| {
        hit.distance.is_finite()
            && hit.distance >= 0.0
            && hit.normal.is_finite()
            && hit.normal.dot(up) >= MIN_SUPPORT_DOT
    };
    match (aabb.filter(valid), terrain.filter(valid)) {
        (Some(aabb), Some(terrain)) => {
            if terrain.distance <= aabb.distance + 1.0e-5 {
                Some(terrain)
            } else {
                Some(aabb)
            }
        }
        (Some(aabb), None) => Some(aabb),
        (None, Some(terrain)) => Some(terrain),
        (None, None) => None,
    }
}

/// Normalized tire force factor: linear to the peak at 1.0, then a bounded
/// falloff that never returns below 1.0 - falloff.
fn tire_curve(normalized_slip: f32, falloff: f32) -> f32 {
    if !normalized_slip.is_finite() || normalized_slip <= 0.0 {
        return 0.0;
    }
    let falloff = if falloff.is_finite() {
        falloff.clamp(0.0, 0.9)
    } else {
        0.0
    };
    if normalized_slip <= 1.0 {
        normalized_slip
    } else {
        1.0 - falloff * (1.0 - 1.0 / normalized_slip)
    }
}

/// Odd, bounded longitudinal force. Below the grip limit the demand is returned
/// unchanged; above it the curve saturates and sheds at most the authored
/// falloff. This preserves braking behavior while making the tire deterministic.
fn tire_force(demand: f32, grip_force: f32, falloff: f32) -> f32 {
    if !demand.is_finite() || !grip_force.is_finite() || grip_force <= 0.0 {
        return 0.0;
    }
    let normalized = demand.abs() / grip_force;
    demand.signum() * grip_force * tire_curve(normalized, falloff)
}

fn warm_capable(kind: JointKind) -> bool {
    // Only always-active rows are warm started. Limit rows (cone/twist/motor
    // stops) become inactive between steps; replaying their previous impulse
    // would pump energy into the body.
    matches!(
        kind,
        JointKind::Distance | JointKind::Weld | JointKind::Breakable
    )
}

fn exceeds_break_threshold(joint: &PhysicsJoint, impulse: f32, dt: f32) -> bool {
    joint
        .break_impulse
        .is_some_and(|limit| impulse > limit)
        || joint
            .break_force
            .is_some_and(|limit| impulse / dt > limit)
}

fn solve_extended(
    joint: &PhysicsJoint,
    accum: &mut Accum,
    a: &Endpoint,
    b: &Endpoint,
    dt: f32,
) -> (Vec3, Vec3) {
    match joint.kind {
        JointKind::Spring => solve_spring(joint, accum, a, b, dt),
        JointKind::Rope => solve_rope(joint, accum, a, b, dt),
        JointKind::Distance => solve_distance(joint, accum, a, b, dt),
        JointKind::Weld | JointKind::Breakable => solve_weld(joint, accum, a, b, dt),
        JointKind::Motor => solve_motor(joint, accum, a, b, dt),
        JointKind::ConeTwist => solve_cone_twist(joint, accum, a, b, dt),
        JointKind::Fixed | JointKind::Hinge | JointKind::Slider | JointKind::Ball => {
            (Vec3::ZERO, Vec3::ZERO)
        }
    }
}

fn solve_spring(
    joint: &PhysicsJoint,
    accum: &mut Accum,
    a: &Endpoint,
    b: &Endpoint,
    dt: f32,
) -> (Vec3, Vec3) {
    if accum.spring_applied {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    accum.spring_applied = true;
    let offset = b.anchor - a.anchor;
    let distance = offset.length();
    let Some(axis) = offset.try_normalize() else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    let effective = linear_denominator(a, b, axis);
    if effective <= MIN_EFFECTIVE_MASS {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    let separation = (b.velocity() - a.velocity()).dot(axis);
    let spring_force = joint.stiffness * (distance - joint.rest_length);
    let damping_force = joint.damping * separation;
    let damping_stop = separation.abs() / effective;
    let damping_impulse = (damping_force * dt).clamp(-damping_stop, damping_stop);
    let impulse = (spring_force * dt + damping_impulse).clamp(-MAX_SPRING_IMPULSE, MAX_SPRING_IMPULSE);
    let impulse = axis * impulse;
    accum.linear += impulse;
    (impulse, Vec3::ZERO)
}

fn solve_rope(
    joint: &PhysicsJoint,
    accum: &mut Accum,
    a: &Endpoint,
    b: &Endpoint,
    dt: f32,
) -> (Vec3, Vec3) {
    let offset = b.anchor - a.anchor;
    let distance = offset.length();
    let Some(axis) = offset.try_normalize() else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    let overshoot = distance - joint.rest_length;
    if overshoot <= 0.0 {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    let target = bias(overshoot, dt);
    let impulse = linear_impulse(a, b, axis, target);
    if impulse.dot(axis) < 0.0 {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    accum.linear += impulse;
    (impulse, Vec3::ZERO)
}

fn solve_distance(
    joint: &PhysicsJoint,
    accum: &mut Accum,
    a: &Endpoint,
    b: &Endpoint,
    dt: f32,
) -> (Vec3, Vec3) {
    let offset = b.anchor - a.anchor;
    let distance = offset.length();
    let Some(axis) = offset.try_normalize() else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    let target = bias(distance - joint.rest_length, dt);
    let impulse = linear_impulse(a, b, axis, target);
    accum.linear += impulse;
    (impulse, Vec3::ZERO)
}

fn solve_weld(
    _joint: &PhysicsJoint,
    accum: &mut Accum,
    a: &Endpoint,
    b: &Endpoint,
    dt: f32,
) -> (Vec3, Vec3) {
    let error = b.anchor - a.anchor;
    let mut linear = Vec3::ZERO;
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        linear += linear_impulse(a, b, axis, bias(error.dot(axis), dt));
    }
    let angle_error = orientation_error(a, b);
    let mut angular = Vec3::ZERO;
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        angular += angular_impulse(
            a,
            b,
            axis,
            (angle_error.dot(axis) * BIAS / dt)
                .clamp(-MAX_ANGULAR_CORRECTION, MAX_ANGULAR_CORRECTION),
        );
    }
    accum.linear += linear;
    accum.angular += angular;
    (linear, angular)
}

fn solve_motor(
    joint: &PhysicsJoint,
    accum: &mut Accum,
    a: &Endpoint,
    b: &Endpoint,
    dt: f32,
) -> (Vec3, Vec3) {
    let error = b.anchor - a.anchor;
    let mut linear = Vec3::ZERO;
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        linear += linear_impulse(a, b, axis, bias(error.dot(axis), dt));
    }
    let Some(axis_a) = (a.orientation * joint.local_axis.normalize()).try_normalize() else {
        accum.linear += linear;
        return (linear, Vec3::ZERO);
    };
    let Some(axis_b) = (b.orientation * joint.target_axis.normalize()).try_normalize() else {
        accum.linear += linear;
        return (linear, Vec3::ZERO);
    };
    let tangent_a = a.orientation * joint.local_axis.normalize().any_orthonormal_vector();
    let binormal = axis_a.cross(tangent_a);
    let alignment = axis_a.cross(axis_b);
    let mut angular = angular_impulse(
        a,
        b,
        tangent_a,
        bias(alignment.dot(tangent_a), dt),
    ) + angular_impulse(a, b, binormal, bias(alignment.dot(binormal), dt));

    let tangent_b = b.orientation * joint.target_axis.normalize().any_orthonormal_vector();
    let angle = twist_angle(axis_a, tangent_a, tangent_b);
    let mut limited = false;
    if let Some([min, max]) = joint.limits {
        if angle < min {
            limited = true;
            angular += angular_impulse(a, b, axis_a, bias(min - angle, dt));
        } else if angle > max {
            limited = true;
            angular += angular_impulse(a, b, axis_a, bias(max - angle, dt));
        }
    }
    if !limited {
        if let Some(motor) = joint.motor {
            if motor.max_force > 0.0 && motor.max_force.is_finite() {
                let speed_cap = if motor.velocity.abs() > 1.0e-6 {
                    motor.velocity.abs()
                } else {
                    MAX_MOTOR_TARGET_SPEED
                };
                let target_speed = match joint.motor_target {
                    Some(target) => ((target - angle) * MOTOR_TARGET_GAIN)
                        .clamp(-speed_cap, speed_cap),
                    None => motor.velocity.clamp(-speed_cap, speed_cap),
                };
                let raw = angular_impulse(a, b, axis_a, target_speed).dot(axis_a);
                let budget = (motor.max_force * dt).min(1.0e7);
                let total = (accum.motor + raw).clamp(-budget, budget);
                let delta = total - accum.motor;
                accum.motor = total;
                angular += axis_a * delta;
            }
        }
    }
    accum.linear += linear;
    accum.angular += angular;
    (linear, angular)
}

fn solve_cone_twist(
    joint: &PhysicsJoint,
    accum: &mut Accum,
    a: &Endpoint,
    b: &Endpoint,
    dt: f32,
) -> (Vec3, Vec3) {
    let error = b.anchor - a.anchor;
    let mut linear = Vec3::ZERO;
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        linear += linear_impulse(a, b, axis, bias(error.dot(axis), dt));
    }
    let Some(axis_a) = (a.orientation * joint.local_axis.normalize()).try_normalize() else {
        accum.linear += linear;
        return (linear, Vec3::ZERO);
    };
    let Some(axis_b) = (b.orientation * joint.target_axis.normalize()).try_normalize() else {
        accum.linear += linear;
        return (linear, Vec3::ZERO);
    };
    let mut angular = Vec3::ZERO;
    if let Some([min, max]) = joint.limits {
        let angle = axis_a.dot(axis_b).clamp(-1.0, 1.0).acos();
        if angle > max {
            let direction = axis_a
                .cross(axis_b)
                .try_normalize()
                .unwrap_or_else(|| axis_a.any_orthonormal_vector());
            angular += angular_impulse(a, b, direction, bias(angle - max, dt));
        } else if angle < min {
            let direction = axis_b
                .cross(axis_a)
                .try_normalize()
                .unwrap_or_else(|| axis_a.any_orthonormal_vector());
            angular += angular_impulse(a, b, direction, bias(min - angle, dt));
        }
    }
    let tangent_a = a.orientation * joint.local_axis.normalize().any_orthonormal_vector();
    let tangent_b = b.orientation * joint.target_axis.normalize().any_orthonormal_vector();
    let twist = twist_angle(axis_a, tangent_a, tangent_b);
    if let Some([min, max]) = joint.twist_limits {
        if twist < min {
            angular += angular_impulse(a, b, axis_a, bias(min - twist, dt));
        } else if twist > max {
            angular += angular_impulse(a, b, axis_a, bias(max - twist, dt));
        }
    }
    accum.linear += linear;
    accum.angular += angular;
    (linear, angular)
}

fn twist_angle(axis_a: Vec3, tangent_a: Vec3, tangent_b: Vec3) -> f32 {
    let tangent_a = tangent_a - axis_a * tangent_a.dot(axis_a);
    let tangent_b = tangent_b - axis_a * tangent_b.dot(axis_a);
    let (Some(tangent_a), Some(tangent_b)) =
        (tangent_a.try_normalize(), tangent_b.try_normalize())
    else {
        return 0.0;
    };
    axis_a
        .dot(tangent_b.cross(tangent_a))
        .atan2(tangent_b.dot(tangent_a))
}

fn orientation_error(a: &Endpoint, b: &Endpoint) -> Vec3 {
    let delta = (b.orientation * a.orientation.inverse()).normalize();
    let (axis, angle) = delta.to_axis_angle();
    let angle = if angle > std::f32::consts::PI {
        angle - std::f32::consts::TAU
    } else {
        angle
    };
    axis * angle
}

fn bias(error: f32, dt: f32) -> f32 {
    (error * BIAS / dt).clamp(-MAX_CORRECTION_SPEED, MAX_CORRECTION_SPEED)
}

fn linear_denominator(a: &Endpoint, b: &Endpoint, axis: Vec3) -> f32 {
    let arm_a = a.arm.cross(axis);
    let arm_b = b.arm.cross(axis);
    axis.dot(axis * (a.linear_mask * a.inv_mass + b.linear_mask * b.inv_mass))
        + arm_a.dot(a.inv_inertia * arm_a)
        + arm_b.dot(b.inv_inertia * arm_b)
}

fn linear_impulse(a: &Endpoint, b: &Endpoint, axis: Vec3, target_speed: f32) -> Vec3 {
    let denominator = linear_denominator(a, b, axis);
    if denominator <= MIN_EFFECTIVE_MASS {
        return Vec3::ZERO;
    }
    let relative = (a.velocity() - b.velocity()).dot(axis);
    axis * ((target_speed - relative) / denominator)
}

fn angular_impulse(a: &Endpoint, b: &Endpoint, axis: Vec3, target_speed: f32) -> Vec3 {
    let denominator = axis.dot((a.inv_inertia + b.inv_inertia) * axis);
    if denominator <= MIN_EFFECTIVE_MASS {
        return Vec3::ZERO;
    }
    let relative = (a.angular - b.angular).dot(axis);
    axis * ((target_speed - relative) / denominator)
}

fn apply(
    scene: &mut SceneGraph,
    id: SceneNodeId,
    endpoint: &Endpoint,
    linear: Vec3,
    angular: Vec3,
) {
    if endpoint.inv_mass == 0.0 || (linear == Vec3::ZERO && angular == Vec3::ZERO) {
        return;
    }
    let body = &mut scene.get_mut(id).unwrap().rigid_body;
    let dv = endpoint.linear_mask * linear * endpoint.inv_mass;
    let dw = endpoint.inv_inertia * (angular + endpoint.arm.cross(linear));
    body.velocity += dv;
    body.angular_velocity += dw;
    if dv.length_squared().max(dw.length_squared()) > 1.0e-6 {
        body.sleeping = false;
        body.sleep_timer = 0.0;
    }
}

fn axis_mask(locked: [bool; 3]) -> Vec3 {
    Vec3::from_array(locked.map(|locked| if locked { 0.0 } else { 1.0 }))
}

fn contact_denominator(
    inv_mass: f32,
    inv_inertia: Mat3,
    arm: Vec3,
    axis: Vec3,
) -> f32 {
    let angular = arm.cross(axis);
    inv_mass + angular.dot(inv_inertia * angular)
}

fn apply_vehicle_impulse(
    scene: &mut SceneGraph,
    id: SceneNodeId,
    center: Vec3,
    inv_mass: f32,
    inv_inertia: Mat3,
    point: Vec3,
    impulse: Vec3,
) {
    if !impulse.is_finite() {
        return;
    }
    let Some(node) = scene.get_mut(id) else {
        return;
    };
    let translation_locks = node.rigid_body.translation_locks;
    let rotation_locks = node.rigid_body.rotation_locks;
    let mut delta = impulse * inv_mass;
    for axis in 0..3 {
        if translation_locks[axis] {
            delta[axis] = 0.0;
        }
    }
    let mut omega = inv_inertia * ((point - center).cross(impulse));
    for axis in 0..3 {
        if rotation_locks[axis] {
            omega[axis] = 0.0;
        }
    }
    node.rigid_body.velocity += delta;
    node.rigid_body.angular_velocity += omega;
    if delta.length_squared().max(omega.length_squared()) > 1.0e-8 {
        node.rigid_body.sleeping = false;
        node.rigid_body.sleep_timer = 0.0;
    }
}

fn sanitize_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn move_towards(value: f32, target: f32, max_delta: f32) -> f32 {
    let delta = (target - value).clamp(-max_delta, max_delta);
    value + delta
}

fn raycast_ground(
    scene: &SceneGraph,
    owner: SceneNodeId,
    spatial: &SpatialIndex,
    candidates: &mut Vec<SceneNodeId>,
    origin: Vec3,
    direction: Vec3,
    max_distance: f32,
    up: Vec3,
) -> Option<GroundHit> {
    if !origin.is_finite() || !direction.is_finite() || max_distance <= 0.0 {
        return None;
    }
    let end = origin + direction * max_distance;
    let padding = Vec3::splat(0.02);
    spatial.query(
        Aabb {
            min: origin.min(end) - padding,
            max: origin.max(end) + padding,
        },
        candidates,
    );
    if candidates.len() > MAX_RAY_CANDIDATES {
        candidates.truncate(MAX_RAY_CANDIDATES);
    }
    let owner_collider = scene.get(owner).map(|node| &node.collider);
    let mut best: Option<(f32, GroundHit, SceneNodeId)> = None;
    for &candidate in candidates.iter() {
        if candidate == owner || is_owned_by(scene, owner, candidate) {
            continue;
        }
        let Some(node) = scene.get(candidate) else {
            continue;
        };
        if !scene.is_valid_node(candidate)
            || (node.rigid_body.enabled && node.rigid_body.is_trigger)
            || node.collider.collider_type == raf_core::scene::ColliderType::None
        {
            continue;
        }
        if let Some(owner_collider) = owner_collider {
            if !owner_collider.interacts_with(&node.collider) {
                continue;
            }
        }
        let Some(shape) = spatial
            .shape(candidate)
            .or_else(|| BoxShape::from_scene(scene, candidate))
        else {
            continue;
        };
        let Some((distance, normal)) = ray_box(origin, direction, shape, max_distance) else {
            continue;
        };
        if normal.dot(up) < 0.25 {
            continue;
        }
        let hit = GroundHit {
            distance,
            point: origin + direction * distance,
            normal,
            friction: 1.0,
            terrain: false,
        };
        if best.as_ref().is_none_or(|(best_distance, _, best_id)| {
            distance < *best_distance || (distance == *best_distance && candidate.0 < best_id.0)
        }) {
            best = Some((distance, hit, candidate));
        }
    }
    best.map(|(_, hit, _)| hit)
}

fn is_owned_by(scene: &SceneGraph, owner: SceneNodeId, candidate: SceneNodeId) -> bool {
    let mut cursor = Some(candidate);
    for _ in 0..256 {
        let Some(id) = cursor else {
            return false;
        };
        if id == owner || crate::physics_dynamics::collider_owner(scene, id) == owner {
            return true;
        }
        cursor = scene.get(id).and_then(|node| node.parent);
    }
    false
}

fn ray_box(
    origin: Vec3,
    direction: Vec3,
    shape: BoxShape,
    max_distance: f32,
) -> Option<(f32, Vec3)> {
    let mut enter = 0.0f32;
    let mut exit = max_distance;
    let mut normal = Vec3::ZERO;
    for edge in shape.edges {
        let extent = edge.length();
        if extent <= 1.0e-6 || !extent.is_finite() {
            continue;
        }
        let axis = edge / extent;
        let origin_offset = (origin - shape.center).dot(axis);
        let ray_speed = direction.dot(axis);
        if ray_speed.abs() < 1.0e-8 {
            if origin_offset.abs() > extent {
                return None;
            }
            continue;
        }
        let near = (-extent - origin_offset) / ray_speed;
        let far = (extent - origin_offset) / ray_speed;
        let (near, far) = if near <= far { (near, far) } else { (far, near) };
        if near > enter {
            enter = near;
            normal = if ray_speed > 0.0 { -axis } else { axis };
        }
        exit = exit.min(far);
        if enter > exit || exit < 0.0 {
            return None;
        }
    }
    if enter > max_distance {
        return None;
    }
    if normal == Vec3::ZERO {
        normal = -direction;
    }
    Some((enter.max(0.0), normal.normalize_or(Vec3::Y)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{PhysicsWorld, VehicleTerrainHit, VehicleTerrainQuery};
    use crate::terrain::{TerrainQuery, TerrainSample};
    use raf_core::scene::joint::JointMotor;
    use raf_core::scene::{Aabb, ColliderType, Primitive};
    use raf_core::terrain::ChunkCoord;
    use std::cell::Cell;

    fn static_anchor(scene: &mut SceneGraph, name: &str, position: Vec3) -> SceneNodeId {
        let id = scene.add_root(name);
        let node = scene.get_mut(id).unwrap();
        node.position = position;
        node.rigid_body.enabled = true;
        node.rigid_body.body_type = RigidBodyType::Static;
        node.rigid_body.use_gravity = false;
        id
    }

    fn dynamic_body(scene: &mut SceneGraph, name: &str, position: Vec3, mass: f32) -> SceneNodeId {
        let id = scene.add_root(name);
        let node = scene.get_mut(id).unwrap();
        node.position = position;
        node.rigid_body.enabled = true;
        node.rigid_body.body_type = RigidBodyType::Dynamic;
        node.rigid_body.use_gravity = false;
        node.rigid_body.damping = 0.0;
        node.rigid_body.angular_damping = 0.0;
        node.rigid_body.mass = mass;
        id
    }

    fn give_cube_collider(scene: &mut SceneGraph, id: SceneNodeId) {
        let node = scene.get_mut(id).unwrap();
        node.collider.collider_type = ColliderType::Aabb;
        node.collider.aabb = Aabb {
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
        };
    }

    fn add_joint(scene: &mut SceneGraph, owner: SceneNodeId, joint: PhysicsJoint) {
        scene
            .get_mut(owner)
            .unwrap()
            .physics_joints
            .push(joint);
    }

    fn target_uuid(scene: &SceneGraph, id: SceneNodeId) -> Uuid {
        scene.get(id).unwrap().uuid
    }

    fn world_position(scene: &SceneGraph, id: SceneNodeId) -> Vec3 {
        scene.world_matrix(id).transform_point3(Vec3::ZERO)
    }

    #[test]
    fn spring_settles_at_rest_length_without_oscillating() {
        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let bob = dynamic_body(&mut scene, "Bob", Vec3::new(2.0, 0.0, 0.0), 1.0);
        let mut joint = PhysicsJoint::link(
            target_uuid(&scene, anchor),
            JointKind::Spring,
            Vec3::ZERO,
            Vec3::ZERO,
            1.0,
        );
        joint.stiffness = 100.0;
        joint.damping = 20.0;
        add_joint(&mut scene, bob, joint);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        for _ in 0..600 {
            physics
                .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
        }
        let distance = (world_position(&scene, bob) - world_position(&scene, anchor)).length();
        assert!(
            (distance - 1.0).abs() < 0.02,
            "spring settled at {distance}"
        );
        assert!(
            scene.get(bob).unwrap().rigid_body.velocity.length() < 0.1,
            "spring did not damp: {:?}",
            scene.get(bob).unwrap().rigid_body.velocity
        );
    }

    #[test]
    fn distance_holds_rest_length_and_rope_never_stretches_past_it() {
        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let bob = dynamic_body(&mut scene, "Distance", Vec3::new(2.0, 0.0, 0.0), 1.0);
        let anchor_uuid = target_uuid(&scene, anchor);
        add_joint(
            &mut scene,
            bob,
            PhysicsJoint::link(
                anchor_uuid,
                JointKind::Distance,
                Vec3::ZERO,
                Vec3::ZERO,
                1.0,
            ),
        );
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        for _ in 0..600 {
            physics
                .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
        }
        let distance = (world_position(&scene, bob) - world_position(&scene, anchor)).length();
        assert!(
            (distance - 1.0).abs() < 0.02,
            "distance joint settled at {distance}"
        );

        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let rope = dynamic_body(&mut scene, "Rope", Vec3::new(2.0, 0.0, 0.0), 1.0);
        let anchor_uuid = target_uuid(&scene, anchor);
        add_joint(
            &mut scene,
            rope,
            PhysicsJoint::link(
                anchor_uuid,
                JointKind::Rope,
                Vec3::ZERO,
                Vec3::ZERO,
                1.0,
            ),
        );
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        for _ in 0..600 {
            physics
                .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
        }
        let distance = (world_position(&scene, rope) - world_position(&scene, anchor)).length();
        assert!(
            distance <= 1.02,
            "rope stretched past its limit: {distance}"
        );
        assert!(
            distance >= 0.95,
            "rope should settle taut, not collapse: {distance}"
        );
    }

    #[test]
    fn weld_aligns_anchors_and_break_threshold_stops_constraining() {
        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let body = dynamic_body(&mut scene, "Weld", Vec3::new(0.2, 0.0, 0.0), 1.0);
        let anchor_uuid = target_uuid(&scene, anchor);
        add_joint(
            &mut scene,
            body,
            PhysicsJoint::new(
                anchor_uuid,
                JointKind::Weld,
                Vec3::ZERO,
                Vec3::ZERO,
            ),
        );
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        for _ in 0..240 {
            physics
                .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
        }
        let distance = (world_position(&scene, body) - world_position(&scene, anchor)).length();
        assert!(distance < 0.01, "weld did not align anchors: {distance}");

        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let body = dynamic_body(&mut scene, "Breakable", Vec3::ZERO, 1.0);
        scene.get_mut(body).unwrap().rigid_body.velocity = Vec3::X * 10.0;
        let mut joint = PhysicsJoint::new(
            target_uuid(&scene, anchor),
            JointKind::Breakable,
            Vec3::ZERO,
            Vec3::ZERO,
        );
        joint.break_impulse = Some(0.01);
        add_joint(&mut scene, body, joint);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        physics
            .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
            .unwrap();
        assert_eq!(physics.joint_breaks().len(), 1);
        assert!(
            (scene.get(body).unwrap().rigid_body.velocity.x - 10.0).abs() < 1e-4,
            "a broken joint must not apply its failing impulse"
        );
        physics
            .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
            .unwrap();
        assert!(
            physics.joint_breaks().is_empty(),
            "a broken joint must stay broken until edited"
        );
        assert!((scene.get(body).unwrap().rigid_body.velocity.x - 10.0).abs() < 1e-4);
    }

    #[test]
    fn motor_reaches_its_angular_target_and_respects_limits() {
        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let rotor = dynamic_body(&mut scene, "Rotor", Vec3::ZERO, 1.0);
        give_cube_collider(&mut scene, rotor);
        let mut joint = PhysicsJoint::new(
            target_uuid(&scene, anchor),
            JointKind::Motor,
            Vec3::ZERO,
            Vec3::ZERO,
        );
        joint.local_axis = Vec3::Y;
        joint.target_axis = Vec3::Y;
        joint.limits = Some([-1.4, 1.4]);
        joint.motor = Some(JointMotor {
            velocity: 5.0,
            max_force: 1_000.0,
        });
        joint.motor_target = Some(0.8);
        add_joint(&mut scene, rotor, joint);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        for _ in 0..240 {
            physics
                .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
        }
        let angle = scene.get(rotor).unwrap().rotation.y.to_radians();
        assert!(
            (angle - 0.8).abs() < 0.12,
            "motor target angle {angle} did not converge to 0.8"
        );
        assert!(angle <= 1.4 + 0.05);
    }

    #[test]
    fn cone_twist_limits_clamp_swing_and_twist() {
        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let body = dynamic_body(&mut scene, "Cone", Vec3::ZERO, 1.0);
        give_cube_collider(&mut scene, body);
        let mut joint = PhysicsJoint::new(
            target_uuid(&scene, anchor),
            JointKind::ConeTwist,
            Vec3::ZERO,
            Vec3::ZERO,
        );
        joint.local_axis = Vec3::Y;
        joint.target_axis = Vec3::Y;
        joint.limits = Some([0.0, 0.15]);
        joint.twist_limits = Some([-0.10, 0.10]);
        add_joint(&mut scene, body, joint);
        scene.get_mut(body).unwrap().rigid_body.angular_velocity =
            Vec3::X * 1.5 + Vec3::Y * 1.5;
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        for _ in 0..240 {
            physics
                .step_with_gravity(&mut scene, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
        }
        let rotation = scene
            .world_matrix(body)
            .to_scale_rotation_translation()
            .1
            .normalize();
        let axis = rotation * Vec3::Y;
        let cone = axis.dot(Vec3::Y).clamp(-1.0, 1.0).acos();
        let tangent_a = rotation * Vec3::Y.any_orthonormal_vector();
        let tangent_b = Vec3::Y.any_orthonormal_vector();
        let twist = twist_angle(Vec3::Y, tangent_a, tangent_b);
        assert!(cone <= 0.20, "cone angle exceeded its limit: {cone}");
        assert!(
            twist.abs() <= 0.15,
            "twist angle exceeded its limit: {twist}"
        );
    }

    fn vehicle_floor(scene: &mut SceneGraph) -> SceneNodeId {
        let id = scene.add_root_with_primitive("Floor", Primitive::Cube);
        let node = scene.get_mut(id).unwrap();
        node.position = Vec3::new(0.0, -0.5, 0.0);
        node.scale = Vec3::new(20.0, 1.0, 20.0);
        node.collider.collider_type = ColliderType::Aabb;
        node.collider.aabb = Aabb {
            min: Vec3::splat(-0.5),
            max: Vec3::splat(0.5),
        };
        id
    }

    #[test]
    fn vehicle_suspension_clamps_travel_and_pushes_up() {
        let mut scene = SceneGraph::new();
        vehicle_floor(&mut scene);
        let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
        let config = VehicleConfig::default();
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let report = physics
            .step_vehicle(
                &mut scene,
                body,
                &config,
                VehicleControls::default(),
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
            )
            .unwrap();
        assert_eq!(report.grounded_wheels, 4, "{report:?}");
        assert!(
            report.max_compression <= config.wheels[0].suspension_travel + 1e-5,
            "suspension travel was not clamped: {report:?}"
        );
        assert!(report.suspension_force > 0.0, "{report:?}");
        assert!(
            scene.get(body).unwrap().rigid_body.velocity.y > 0.0,
            "suspension force must point up: {:?}",
            scene.get(body).unwrap().rigid_body.velocity
        );
    }

    #[test]
    fn vehicle_mass_comes_from_rigid_body_and_changes_acceleration() {
        fn forward_speed(mass: f32) -> f32 {
            let mut scene = SceneGraph::new();
            vehicle_floor(&mut scene);
            let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), mass);
            let config = VehicleConfig::default();
            let mut physics = PhysicsWorld::prepare(&scene).unwrap();
            let report = physics
                .step_vehicle(
                    &mut scene,
                    body,
                    &config,
                    VehicleControls {
                        throttle: 1.0,
                        ..VehicleControls::default()
                    },
                    1.0 / 60.0,
                    Vec3::new(0.0, -9.81, 0.0),
                )
                .unwrap();
            assert!(report.forward_speed > 0.0, "{report:?}");
            report.forward_speed
        }

        let light = forward_speed(600.0);
        let heavy = forward_speed(2_400.0);
        assert!(
            light > heavy * 1.5,
            "RigidBody.mass must drive acceleration: light={light}, heavy={heavy}"
        );

        let mut scene = SceneGraph::new();
        vehicle_floor(&mut scene);
        let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 0.0);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap_or_default();
        let error = physics
            .step_vehicle(
                &mut scene,
                body,
                &VehicleConfig::default(),
                VehicleControls::default(),
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
            )
            .expect_err("invalid mass must not use an invented default");
        assert!(error.contains("mass"), "{error}");
    }

    #[test]
    fn vehicle_state_reports_speed_gear_and_wheel_contact() {
        let mut scene = SceneGraph::new();
        vehicle_floor(&mut scene);
        let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
        let config = VehicleConfig::default();
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let report = physics
            .step_vehicle(
                &mut scene,
                body,
                &config,
                VehicleControls {
                    throttle: 1.0,
                    ..VehicleControls::default()
                },
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
            )
            .unwrap();
        let uuid = scene.get(body).unwrap().uuid;
        let state = physics.vehicle_state(uuid).expect("retained vehicle state");
        assert_eq!(state.wheel_count, config.wheels.len());
        assert_eq!(state.speed, report.speed);
        assert_eq!(state.forward_speed, report.forward_speed);
        assert!(state.wheel_grounded.iter().take(4).all(|grounded| *grounded));
        assert!(state.suspension_force.iter().take(4).all(|force| *force > 0.0));
        let telemetry =
            raf_core::scene::vehicle::VehicleTelemetry::from_state(uuid, 1_200.0, state);
        assert!(telemetry.valid);
        assert_eq!(telemetry.contact_count(), 4);
        assert!(telemetry.is_finite());
        assert!(physics.reset_vehicle(uuid));
        assert!(physics.vehicle_state(uuid).is_none());
    }

    #[test]
    fn vehicle_drive_force_follows_forward_axis() {
        let mut scene = SceneGraph::new();
        vehicle_floor(&mut scene);
        let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
        let config = VehicleConfig::default();
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let report = physics
            .step_vehicle(
                &mut scene,
                body,
                &config,
                VehicleControls {
                    throttle: 1.0,
                    ..VehicleControls::default()
                },
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
            )
            .unwrap();
        assert!(report.drive_force > 0.0, "{report:?}");
        assert!(
            scene.get(body).unwrap().rigid_body.velocity.z > 0.0,
            "positive drive torque must move the car along +Z: {:?}",
            scene.get(body).unwrap().rigid_body.velocity
        );
    }

    fn deterministic_world() -> (SceneGraph, PhysicsWorld, Vec<SceneNodeId>) {
        let mut scene = SceneGraph::new();
        let anchor = static_anchor(&mut scene, "Anchor", Vec3::ZERO);
        let spring = dynamic_body(&mut scene, "Spring", Vec3::new(2.0, 0.0, 0.0), 1.0);
        let mut spring_joint = PhysicsJoint::link(
            target_uuid(&scene, anchor),
            JointKind::Spring,
            Vec3::ZERO,
            Vec3::ZERO,
            1.0,
        );
        spring_joint.stiffness = 100.0;
        spring_joint.damping = 20.0;
        add_joint(&mut scene, spring, spring_joint);
        let distance = dynamic_body(&mut scene, "Distance", Vec3::new(0.0, 2.0, 0.0), 1.0);
        let anchor_uuid = target_uuid(&scene, anchor);
        add_joint(
            &mut scene,
            distance,
            PhysicsJoint::link(
                anchor_uuid,
                JointKind::Distance,
                Vec3::ZERO,
                Vec3::ZERO,
                1.2,
            ),
        );
        let rotor = dynamic_body(&mut scene, "Rotor", Vec3::ZERO, 1.0);
        give_cube_collider(&mut scene, rotor);
        let mut motor = PhysicsJoint::new(
            target_uuid(&scene, anchor),
            JointKind::Motor,
            Vec3::ZERO,
            Vec3::ZERO,
        );
        motor.local_axis = Vec3::Y;
        motor.target_axis = Vec3::Y;
        motor.motor = Some(JointMotor {
            velocity: 2.0,
            max_force: 50.0,
        });
        add_joint(&mut scene, rotor, motor);
        let physics = PhysicsWorld::prepare(&scene).unwrap();
        (scene, physics, vec![spring, distance, rotor])
    }

    #[test]
    fn fixed_steps_are_deterministic_across_identical_worlds() {
        let (mut scene_a, mut physics_a, bodies_a) = deterministic_world();
        let (mut scene_b, mut physics_b, bodies_b) = deterministic_world();
        for _ in 0..240 {
            physics_a
                .step_with_gravity(&mut scene_a, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
            physics_b
                .step_with_gravity(&mut scene_b, 1.0 / 60.0, Vec3::ZERO)
                .unwrap();
        }
        for (a, b) in bodies_a.into_iter().zip(bodies_b) {
            let node_a = scene_a.get(a).unwrap();
            let node_b = scene_b.get(b).unwrap();
            assert!((node_a.position - node_b.position).length() < 1e-6);
            assert!((node_a.rotation - node_b.rotation).length() < 1e-6);
            assert!(
                (node_a.rigid_body.velocity - node_b.rigid_body.velocity).length() < 1e-6
            );
            assert!(
                (node_a.rigid_body.angular_velocity - node_b.rigid_body.angular_velocity)
                    .length()
                    < 1e-6
            );
        }
    }
    struct SlopeTerrain {
        base: f32,
        grade: f32,
        friction: f32,
        raycasts: Cell<usize>,
        samples: Cell<usize>,
    }

    impl SlopeTerrain {
        fn new(base: f32, grade: f32, friction: f32) -> Self {
            Self {
                base,
                grade,
                friction,
                raycasts: Cell::new(0),
                samples: Cell::new(0),
            }
        }

        fn normal(&self) -> Vec3 {
            Vec3::new(-self.grade, 1.0, 0.0).normalize()
        }

        fn height(&self, x: f32) -> f32 {
            self.base + self.grade * x
        }
    }

    impl TerrainQuery for SlopeTerrain {
        fn sample_at(&self, world_x: f32, world_z: f32) -> Option<TerrainSample> {
            if !world_x.is_finite() || !world_z.is_finite() {
                return None;
            }
            self.samples.set(self.samples.get() + 1);
            let normal = self.normal();
            Some(TerrainSample {
                height_m: self.height(world_x),
                normal,
                slope_degrees: normal.y.clamp(-1.0, 1.0).acos().to_degrees(),
                node: Uuid::from_u128(1),
                chunk: ChunkCoord::new(0, 0),
                lod: 0,
                layer_index: 0,
                layer_friction: self.friction,
                layer_restitution: 0.0,
            })
        }
    }

    impl VehicleTerrainQuery for SlopeTerrain {
        fn raycast_surface(
            &self,
            origin: Vec3,
            direction: Vec3,
            max_distance_m: f32,
        ) -> Option<VehicleTerrainHit> {
            if !origin.is_finite() || !direction.is_finite() || max_distance_m <= 0.0 {
                return None;
            }
            self.raycasts.set(self.raycasts.get() + 1);
            let denominator = direction.y - self.grade * direction.x;
            if denominator.abs() < 1.0e-8 {
                return None;
            }
            let distance = (self.base + self.grade * origin.x - origin.y) / denominator;
            if !distance.is_finite() || distance < 0.0 || distance > max_distance_m {
                return None;
            }
            Some(VehicleTerrainHit {
                distance_m: distance,
                point: origin + direction * distance,
                normal: self.normal(),
            })
        }
    }

    #[test]
    fn vehicle_wheel_rests_on_slope_and_samples_terrain() {
        let mut scene = SceneGraph::new();
        let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
        let config = VehicleConfig::default();
        let terrain = SlopeTerrain::new(0.0, 0.15, 0.9);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let report = physics
            .step_vehicle_with_terrain(
                &mut scene,
                body,
                &config,
                VehicleControls::default(),
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
                Some(&terrain as &dyn VehicleTerrainQuery),
            )
            .unwrap();
        assert_eq!(report.grounded_wheels, 4, "{report:?}");
        assert_eq!(report.terrain_contacts, 4, "{report:?}");
        assert!(terrain.raycasts.get() >= 4);
        assert!(terrain.samples.get() >= 2);
        assert!(report.terrain_queries > 0);
        assert!(report.terrain_queries <= MAX_TERRAIN_QUERIES_PER_VEHICLE);
        assert!(report.max_compression > 0.0);
        assert!(
            report.max_compression <= config.wheels[0].suspension_travel + 1.0e-5,
            "{report:?}"
        );
        let normal = terrain.normal();
        assert!(normal.y < 0.999, "the test slope must not be flat");
        let velocity = scene.get(body).unwrap().rigid_body.velocity;
        assert!(
            velocity.dot(normal) > 0.0,
            "suspension must push along the terrain normal: velocity={velocity:?}, normal={normal:?}"
        );
    }

    #[test]
    fn vehicle_terrain_support_wins_only_when_closer_than_aabb() {
        fn run(terrain_base: f32) -> (VehicleStepReport, VehicleState, f32, Cell<usize>) {
            let mut scene = SceneGraph::new();
            vehicle_floor(&mut scene);
            let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.5, 0.0), 1_200.0);
            let config = VehicleConfig::default();
            let terrain = SlopeTerrain::new(terrain_base, 0.0, 0.9);
            let mut physics = PhysicsWorld::prepare(&scene).unwrap();
            let report = physics
                .step_vehicle_with_terrain(
                    &mut scene,
                    body,
                    &config,
                    VehicleControls::default(),
                    1.0 / 60.0,
                    Vec3::new(0.0, -9.81, 0.0),
                    Some(&terrain as &dyn VehicleTerrainQuery),
                )
                .unwrap();
            let uuid = scene.get(body).unwrap().uuid;
            let state = *physics.vehicle_state(uuid).unwrap();
            let vertical = scene.get(body).unwrap().rigid_body.velocity.y;
            (report, state, vertical, terrain.raycasts)
        }

        // Terrain is closer to the mount than the floor: terrain support wins.
        let (report, _, vertical, raycasts) = run(0.1);
        assert_eq!(report.terrain_contacts, 4, "{report:?}");
        assert_eq!(report.grounded_wheels, 4, "{report:?}");
        assert!(raycasts.get() >= 4);
        assert!(vertical > 0.0);

        // The floor is closer: the AABB fallback must win even though terrain
        // queries still ran.
        let (report, _, vertical, raycasts) = run(-0.1);
        assert_eq!(report.terrain_contacts, 0, "{report:?}");
        assert_eq!(report.grounded_wheels, 4, "{report:?}");
        assert!(raycasts.get() >= 4);
        assert!(vertical > 0.0);
    }

    #[test]
    fn vehicle_terrain_friction_damps_lateral_slip() {
        fn lateral_after(friction: f32) -> (f32, VehicleStepReport) {
            let mut scene = SceneGraph::new();
            let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
            scene.get_mut(body).unwrap().rigid_body.velocity = Vec3::X * 2.0;
            let config = VehicleConfig::default();
            let terrain = SlopeTerrain::new(0.0, 0.0, friction);
            let mut physics = PhysicsWorld::prepare(&scene).unwrap();
            let report = physics
                .step_vehicle_with_terrain(
                    &mut scene,
                    body,
                    &config,
                    VehicleControls::default(),
                    1.0 / 60.0,
                    Vec3::new(0.0, -9.81, 0.0),
                    Some(&terrain as &dyn VehicleTerrainQuery),
                )
                .unwrap();
            (
                scene.get(body).unwrap().rigid_body.velocity.x,
                report,
            )
        }

        let (low, low_report) = lateral_after(0.05);
        let (high, high_report) = lateral_after(1.0);
        assert_eq!(low_report.grounded_wheels, 4, "{low_report:?}");
        assert_eq!(high_report.grounded_wheels, 4, "{high_report:?}");
        assert!(
            high < low - 1.0e-3,
            "higher terrain friction must damp more lateral speed: low={low}, high={high}"
        );
        assert!(high.is_finite() && low.is_finite());
    }

    #[test]
    fn vehicle_reverse_accelerates_backward_from_service_brake() {
        let mut scene = SceneGraph::new();
        vehicle_floor(&mut scene);
        let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
        let config = VehicleConfig::default();
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let mut report = VehicleStepReport {
            grounded_wheels: 0,
            max_compression: 0.0,
            suspension_force: 0.0,
            drive_force: 0.0,
            steering: 0.0,
            engine_rpm: 0.0,
            gear: 0,
            reverse: false,
            speed: 0.0,
            forward_speed: 0.0,
            terrain_contacts: 0,
            terrain_queries: 0,
            max_load_factor: 0.0,
            max_slip_ratio: 0.0,
        };
        for _ in 0..90 {
            report = physics
                .step_vehicle(
                    &mut scene,
                    body,
                    &config,
                    VehicleControls {
                        brake: 1.0,
                        ..VehicleControls::default()
                    },
                    1.0 / 60.0,
                    Vec3::new(0.0, -9.81, 0.0),
                )
                .unwrap();
        }
        assert!(report.reverse, "{report:?}");
        assert_eq!(report.gear, 0, "{report:?}");
        assert!(report.forward_speed < -0.5, "{report:?}");
        assert!(report.engine_rpm >= config.idle_rpm, "{report:?}");
        let uuid = scene.get(body).unwrap().uuid;
        let state = physics.vehicle_state(uuid).unwrap();
        assert!(state.reverse);
        assert!(
            state.wheel_angular_velocity.iter().take(4).all(|speed| *speed < 0.0),
            "{state:?}"
        );

        let released = physics
            .step_vehicle(
                &mut scene,
                body,
                &config,
                VehicleControls {
                    throttle: 1.0,
                    ..VehicleControls::default()
                },
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
            )
            .unwrap();
        assert!(!released.reverse, "throttle must leave reverse: {released:?}");
    }

    #[test]
    fn vehicle_tire_curve_is_bounded_and_symmetric() {
        let grip = 5_000.0;
        for demand in [-1.0e6, -10.0, -1.0, 0.0, 0.5, 1.0, 10.0, 1.0e6] {
            let force = tire_force(demand, grip, 0.2);
            assert!(force.is_finite(), "{demand}: {force}");
            assert!(force.abs() <= grip + 1.0e-3, "{demand}: {force}");
            let mirrored = tire_force(-demand, grip, 0.2);
            assert!(
                (force + mirrored).abs() <= 1.0e-3,
                "tire force must be odd: {demand}: {force} vs {mirrored}"
            );
        }
        assert_eq!(tire_force(0.0, grip, 0.2), 0.0);
        for normalized in [0.0, 0.1, 1.0, 2.0, 100.0, f32::INFINITY] {
            let curve = tire_curve(normalized, 0.2);
            assert!(curve.is_finite(), "{normalized}: {curve}");
            assert!((0.0..=1.0).contains(&curve), "{normalized}: {curve}");
        }
        assert!((tire_force(500.0, grip, 0.2) - 500.0).abs() <= 1.0e-3);
    }

    #[test]
    fn vehicle_load_transfer_is_bounded_and_follows_yaw() {
        fn run(yaw_rate: f32) -> (VehicleState, VehicleStepReport) {
            let mut scene = SceneGraph::new();
            vehicle_floor(&mut scene);
            let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
            {
                let node = scene.get_mut(body).unwrap();
                node.rigid_body.velocity = Vec3::Z * 10.0;
                node.rigid_body.angular_velocity = Vec3::Y * yaw_rate;
            }
            let config = VehicleConfig::default();
            let mut physics = PhysicsWorld::prepare(&scene).unwrap();
            let report = physics
                .step_vehicle(
                    &mut scene,
                    body,
                    &config,
                    VehicleControls::default(),
                    1.0 / 60.0,
                    Vec3::new(0.0, -9.81, 0.0),
                )
                .unwrap();
            let uuid = scene.get(body).unwrap().uuid;
            (*physics.vehicle_state(uuid).unwrap(), report)
        }

        let (left_turn, report) = run(2.0);
        assert!(report.max_load_factor <= MAX_LOAD_FACTOR + 1.0e-5, "{report:?}");
        assert!(report.max_load_factor >= 1.0, "{report:?}");
        assert!(
            left_turn.wheel_normal_force[0] > left_turn.wheel_normal_force[1],
            "{left_turn:?}"
        );
        assert!(
            left_turn.wheel_normal_force[2] > left_turn.wheel_normal_force[3],
            "{left_turn:?}"
        );
        for force in left_turn.wheel_normal_force.iter().take(4) {
            assert!(force.is_finite());
            assert!(*force >= 0.0);
            assert!(*force <= MAX_TIRE_NORMAL_FORCE);
        }

        let (right_turn, report) = run(-2.0);
        assert!(report.max_load_factor <= MAX_LOAD_FACTOR + 1.0e-5, "{report:?}");
        assert!(
            right_turn.wheel_normal_force[0] < right_turn.wheel_normal_force[1],
            "{right_turn:?}"
        );
        assert!(
            right_turn.wheel_normal_force[2] < right_turn.wheel_normal_force[3],
            "{right_turn:?}"
        );
    }

    #[test]
    fn vehicle_no_terrain_keeps_aabb_fallback() {
        let mut scene = SceneGraph::new();
        vehicle_floor(&mut scene);
        let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        let report = physics
            .step_vehicle(
                &mut scene,
                body,
                &VehicleConfig::default(),
                VehicleControls::default(),
                1.0 / 60.0,
                Vec3::new(0.0, -9.81, 0.0),
            )
            .unwrap();
        assert_eq!(report.grounded_wheels, 4, "{report:?}");
        assert_eq!(report.terrain_contacts, 0, "{report:?}");
        assert_eq!(report.terrain_queries, 0, "{report:?}");
    }

    #[test]
    fn vehicle_fixed_steps_are_deterministic_with_terrain() {
        fn run() -> Vec<(Vec3, Vec3, f32, bool)> {
            let mut scene = SceneGraph::new();
            let body = dynamic_body(&mut scene, "Car", Vec3::new(0.0, 0.45, 0.0), 1_200.0);
            let config = VehicleConfig::default();
            let terrain = SlopeTerrain::new(0.0, 0.12, 0.9);
            let mut physics = PhysicsWorld::prepare(&scene).unwrap();
            let mut result = Vec::new();
            for tick in 0..120 {
                let steer = if tick < 60 { 0.35 } else { -0.35 };
                let report = physics
                    .step_vehicle_with_terrain(
                        &mut scene,
                        body,
                        &config,
                        VehicleControls {
                            throttle: 0.6,
                            steer,
                            ..VehicleControls::default()
                        },
                        1.0 / 60.0,
                        Vec3::new(0.0, -9.81, 0.0),
                        Some(&terrain as &dyn VehicleTerrainQuery),
                    )
                    .unwrap();
                let node = scene.get(body).unwrap();
                result.push((
                    node.rigid_body.velocity,
                    node.rigid_body.angular_velocity,
                    report.forward_speed,
                    report.reverse,
                ));
            }
            result
        }

        let first = run();
        let second = run();
        assert_eq!(first.len(), second.len());
        for (index, (a, b)) in first.iter().zip(second.iter()).enumerate() {
            assert!((a.0 - b.0).length() <= 1.0e-6, "velocity diverged at {index}");
            assert!(
                (a.1 - b.1).length() <= 1.0e-6,
                "angular velocity diverged at {index}"
            );
            assert!((a.2 - b.2).abs() <= 1.0e-6, "speed diverged at {index}");
            assert_eq!(a.3, b.3, "reverse state diverged at {index}");
        }
    }

    #[test]
    fn vehicle_terrain_queries_are_budgeted_per_tick() {
        let dt = 1.0 / 60.0;
        let gravity = Vec3::new(0.0, -9.81, 0.0);
        let vehicle_count = MAX_TERRAIN_QUERIES_PER_TICK / (4 * MAX_TERRAIN_QUERIES_PER_WHEEL) + 2;
        let mut scene = SceneGraph::new();
        let mut bodies = Vec::with_capacity(vehicle_count);
        for index in 0..vehicle_count {
            let body = dynamic_body(
                &mut scene,
                "Car",
                Vec3::new(index as f32 * 5.0, 0.45, 0.0),
                1_200.0,
            );
            scene.get_mut(body).unwrap().vehicle = Some(VehicleConfig::default());
            bodies.push(body);
        }
        let terrain = SlopeTerrain::new(0.0, 0.0, 0.9);
        let mut physics = PhysicsWorld::prepare(&scene).unwrap();
        physics.begin_vehicle_tick(&scene, dt, gravity).unwrap();
        let mut total = 0usize;
        let mut reports = Vec::with_capacity(vehicle_count);
        for body in bodies {
            let report = physics
                .step_authored_vehicle_with_terrain(
                    &mut scene,
                    body,
                    VehicleControls::default(),
                    dt,
                    gravity,
                    Some(&terrain as &dyn VehicleTerrainQuery),
                )
                .unwrap();
            total += report.terrain_queries;
            reports.push(report);
        }
        assert!(
            total <= MAX_TERRAIN_QUERIES_PER_TICK,
            "terrain query budget exceeded: {total}"
        );
        assert_eq!(
            total, MAX_TERRAIN_QUERIES_PER_TICK,
            "terrain queries must saturate the fixed tick budget exactly"
        );
        assert!(
            reports.last().unwrap().terrain_queries == 0,
            "the last vehicle must fall back once the tick budget is exhausted: {:?}",
            reports.last()
        );
        assert_eq!(reports.last().unwrap().terrain_contacts, 0);
        assert_eq!(
            reports
                .iter()
                .filter(|report| report.terrain_queries > 0)
                .count(),
            vehicle_count - 2
        );
    }

}

