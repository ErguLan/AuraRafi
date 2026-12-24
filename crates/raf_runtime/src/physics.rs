//! Fixed-step physics with oriented box contacts and a retained spatial tree.
#[path = "physics_shapes.rs"]
pub(super) mod shapes;
#[path = "physics_spatial.rs"]
pub(super) mod spatial;

pub use crate::physics_constraints::VehicleStepReport;
pub use crate::physics_dynamics::PhysicsImpact;
pub use crate::physics_joints::JointBreak;
use glam::Vec3;
pub use raf_core::scene::joint::{VehicleConfig, WheelConfig};
pub use raf_core::scene::vehicle::{VehicleControls, VehicleState};
use raf_core::scene::{Aabb, ColliderType, RigidBodyType, SceneGraph, SceneNodeId};
use shapes::BoxShape;
pub use spatial::SpatialMetrics;

/// Terrain raycast result used by vehicle suspension.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleTerrainHit {
    pub distance_m: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

/// Terrain surface access for wheeled bodies.
///
/// `TerrainQuery` supplies deterministic surface samples (height, normal and
/// material friction). The extra raycast is required by raycast suspension and
/// is implemented by `crate::terrain::TerrainCollision`; miss results mean
/// "no resident LOD0 terrain", never an invented plane.
pub trait VehicleTerrainQuery: crate::terrain::TerrainQuery {
    fn raycast_surface(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
    ) -> Option<VehicleTerrainHit>;
}

impl VehicleTerrainQuery for crate::terrain::TerrainCollision<'_> {
    fn raycast_surface(
        &self,
        origin: Vec3,
        direction: Vec3,
        max_distance_m: f32,
    ) -> Option<VehicleTerrainHit> {
        let hit = self.raycast(origin, direction, max_distance_m)?;
        Some(VehicleTerrainHit {
            distance_m: hit.distance_m,
            point: hit.point,
            normal: hit.normal,
        })
    }
}

#[derive(Default)]
pub struct PhysicsWorld {
    dynamic: Vec<SceneNodeId>,
    colliders: Vec<SceneNodeId>,
    active: Vec<SceneNodeId>,
    spatial: spatial::SpatialIndex,
    candidates: Vec<SceneNodeId>,
    contacts: super::physics_contacts::ContactHistory,
    joints: crate::physics_joints::JointSolver,
    constraints: crate::physics_constraints::ConstraintSolver,
    impacts: Vec<PhysicsImpact>,
}
impl PhysicsWorld {
    pub(crate) fn for_animation_preview(scene: &SceneGraph) -> Self {
        let (mut world, _) = Self::prepare_lenient(scene);
        world.spatial.rebuild(scene, &world.colliders);
        world
    }

    /// Earliest contact of an axis-aligned probe with a solid oriented collider.
    pub(crate) fn animation_cast(
        &mut self,
        scene: &SceneGraph,
        owner: SceneNodeId,
        start: Vec3,
        delta: Vec3,
        radius: f32,
    ) -> Option<(f32, Vec3)> {
        if !start.is_finite() || !delta.is_finite() || delta.length_squared() < 1e-10 {
            return None;
        }
        let end = start + delta;
        let padding = Vec3::splat(radius);
        self.spatial.query(
            Aabb {
                min: start.min(end) - padding,
                max: start.max(end) + padding,
            },
            &mut self.candidates,
        );
        let probe = BoxShape {
            center: start,
            edges: [Vec3::X * radius, Vec3::Y * radius, Vec3::Z * radius],
        };
        self.candidates
            .iter()
            .copied()
            .filter_map(|id| {
                let node = scene.get(id)?;
                if node.rigid_body.enabled && node.rigid_body.is_trigger {
                    return None;
                }
                let mut cursor = Some(id);
                for _ in 0..256 {
                    let Some(id) = cursor else { break };
                    if id == owner {
                        return None;
                    }
                    cursor = scene.get(id).and_then(|node| node.parent);
                }
                let (time, normal) = shapes::sweep(probe, self.spatial.shape(id)?, delta)?;
                (normal.dot(delta) < -1e-5).then_some((time, normal))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    pub fn prepare(scene: &SceneGraph) -> Result<Self, Vec<String>> {
        let (world, errors) = Self::prepare_lenient(scene);
        if errors.is_empty() {
            Ok(world)
        } else {
            Err(errors)
        }
    }

    /// Builds the valid subset of the physics scene and returns recoverable
    /// authoring errors. Runtime Play uses this path so one unsupported
    /// collider cannot prevent the rest of the game from starting.
    pub fn prepare_lenient(scene: &SceneGraph) -> (Self, Vec<String>) {
        let mut world = Self::default();
        let errors = world.refresh(scene);
        (world, errors)
    }

    fn refresh(&mut self, scene: &SceneGraph) -> Vec<String> {
        self.dynamic.clear();
        self.colliders.clear();
        self.active.clear();
        let mut errors = Vec::new();
        for (id, node) in scene.iter().filter(|(id, _)| scene.is_valid_node(*id)) {
            let mut valid = true;
            let mut has_collider = false;
            if node.collider.collider_type != ColliderType::None {
                has_collider = true;
                if node.collider.collider_type != ColliderType::Aabb {
                    valid = false;
                    errors.push(format!(
                        "{}: runtime physics currently supports AABB, not {}",
                        node.name,
                        node.collider.type_label()
                    ));
                }
                if !node.collider.aabb.min.is_finite()
                    || !node.collider.aabb.max.is_finite()
                    || node.collider.aabb.min.cmpgt(node.collider.aabb.max).any()
                    || !node.collider.offset.is_finite()
                {
                    valid = false;
                    errors.push(format!("{}: invalid collider bounds", node.name));
                }
                if node.collider.collider_type == ColliderType::Aabb
                    && world_bounds(scene, id).is_none()
                {
                    valid = false;
                    errors.push(format!(
                        "{}: non-finite collider world transform",
                        node.name
                    ));
                }
            }
            let mut has_body = false;
            if node.rigid_body.enabled {
                has_body = true;
                if !node.rigid_body.velocity.is_finite()
                    || !node.rigid_body.damping.is_finite()
                    || node.rigid_body.damping < 0.0
                    || !node.rigid_body.mass.is_finite()
                    || node.rigid_body.mass <= 0.0
                {
                    valid = false;
                    errors.push(format!(
                        "{}: invalid rigid-body velocity, mass or damping",
                        node.name
                    ));
                }
            }
            if valid {
                if has_collider {
                    self.colliders.push(id);
                }
                if has_body {
                    if node.rigid_body.body_type != RigidBodyType::Static {
                        self.dynamic.push(id);
                    }
                    if node.rigid_body.body_type != RigidBodyType::Static
                        || node.rigid_body.is_trigger
                    {
                        self.active.push(id);
                    }
                }
            }
            if errors.len() >= 32 {
                break;
            }
        }
        errors
    }
    pub fn has_dynamic_bodies(&self) -> bool {
        !self.dynamic.is_empty()
    }
    pub fn step(&mut self, scene: &mut SceneGraph, dt: f32) -> Result<(), String> {
        self.step_with_gravity(scene, dt, Vec3::new(0.0, -9.81, 0.0))
    }
    pub fn step_with_gravity(
        &mut self,
        scene: &mut SceneGraph,
        dt: f32,
        gravity: Vec3,
    ) -> Result<(), String> {
        self.step_with_settings(scene, dt, gravity, true)
    }
    pub fn step_with_settings(
        &mut self,
        scene: &mut SceneGraph,
        dt: f32,
        gravity: Vec3,
        advanced: bool,
    ) -> Result<(), String> {
        self.step_with_terrain(scene, dt, gravity, advanced, None)
    }

    /// Fixed-step physics with an optional resident terrain surface.
    pub fn step_with_terrain(
        &mut self,
        scene: &mut SceneGraph,
        dt: f32,
        gravity: Vec3,
        advanced: bool,
        terrain: Option<&dyn crate::terrain::TerrainQuery>,
    ) -> Result<(), String> {
        self.contacts.events.clear();
        self.impacts.clear();
        if !dt.is_finite() || dt <= 0.0 || !gravity.is_finite() {
            return Err("Physics timestep must be finite and positive".into());
        }
        // Explicit script changes are picked up at the fixed boundary; reuse
        // allocations. Invalid authored bodies are skipped and reported during
        // preparation instead of stopping the whole fixed tick.
        let _ = self.refresh(scene);
        if !advanced {
            self.dynamic.retain(|id| {
                scene.get(*id).is_some_and(|node| {
                    node.rigid_body.is_character
                        || node.rigid_body.body_type == RigidBodyType::Kinematic
                })
            });
            self.active.retain(|id| {
                scene.get(*id).is_some_and(|node| {
                    node.rigid_body.is_character
                        || node.rigid_body.is_trigger
                        || node.rigid_body.body_type == RigidBodyType::Kinematic
                })
            });
        }
        self.active
            .extend(self.colliders.iter().copied().filter(|&id| {
                let owner = crate::physics_dynamics::collider_owner(scene, id);
                owner != id
                    && self
                        .dynamic
                        .binary_search_by_key(&owner.0, |id| id.0)
                        .is_ok()
            }));
        // Platforms must publish their pose before characters read the support delta.
        self.dynamic.sort_unstable_by_key(|id| {
            let node = scene.get(*id).unwrap();
            let stage = if node.rigid_body.body_type == RigidBodyType::Kinematic {
                0
            } else if node.character_controller.is_some() {
                1
            } else {
                2
            };
            (stage, id.0)
        });
        self.spatial.rebuild(scene, &self.colliders);
        self.update_character_bounds(scene, gravity, advanced);
        self.contacts.begin_step(
            scene,
            &self.colliders,
            &self.active,
            &self.spatial,
            advanced,
        );
        for index in 0..self.dynamic.len() {
            let id = self.dynamic[index];
            if !scene.is_valid_node(id) {
                continue;
            }
            let node = scene.get(id).ok_or("physics body missing")?;
            if !node.rigid_body.enabled {
                continue;
            }
            if node.character_controller.is_some() {
                crate::physics_character::step_character(
                    scene,
                    &self.spatial,
                    id,
                    gravity,
                    dt,
                    advanced,
                    terrain,
                    &mut self.candidates,
                )?;
                if scene.get(id).is_some_and(|node| !node.children.is_empty()) {
                    self.spatial.rebuild(scene, &self.colliders);
                }
                self.update_character_bounds(scene, gravity, advanced);
                continue;
            }
            if advanced
                && node.rigid_body.body_type == RigidBodyType::Dynamic
                && !node.rigid_body.is_character
            {
                crate::physics_dynamics::step_body(
                    scene,
                    &mut self.spatial,
                    id,
                    gravity,
                    dt,
                    terrain,
                    &mut self.candidates,
                    &mut self.impacts,
                )?;
                if scene.get(id).is_some_and(|node| !node.children.is_empty()) {
                    self.spatial.rebuild(scene, &self.colliders);
                    self.update_character_bounds(scene, gravity, advanced);
                } else if let Some(shape) = BoxShape::from_scene(scene, id) {
                    self.spatial.update_shape(id, shape);
                }
                continue;
            }
            let mut velocity = node.rigid_body.velocity;
            let dynamic = node.rigid_body.body_type == RigidBodyType::Dynamic;
            if dynamic && node.rigid_body.use_gravity {
                velocity += gravity * dt;
            }
            if dynamic {
                velocity *= (1.0 - node.rigid_body.damping * dt).clamp(0.0, 1.0);
            }
            let mut delta = velocity * dt;
            if !delta.is_finite() {
                return Err("physics produced a non-finite displacement".into());
            }
            let trigger = node.rigid_body.is_trigger;
            let body_shape = if node.collider.collider_type == ColliderType::Aabb {
                BoxShape::from_scene(scene, id)
            } else {
                None
            };
            let mut correction = glam::Vec3::ZERO;
            // Kinematic velocity is prescribed: no gravity, damping or collision response.
            if dynamic && !trigger {
                if let Some(mut body) = body_shape {
                    for _ in 0..4 {
                        self.spatial.query(body.bounds(), &mut self.candidates);
                        let mut changed = false;
                        for &other in &self.candidates {
                            if skip_collision(scene, id, other) {
                                continue;
                            }
                            if let Some(shift) = BoxShape::from_scene(scene, other)
                                .and_then(|obstacle| shapes::penetration(body, obstacle))
                            {
                                let normal = shift.normalize_or_zero();
                                velocity -= normal * velocity.dot(normal).min(0.0);
                                body = body.translated(shift);
                                correction += shift;
                                changed = true;
                            }
                        }
                        if !changed {
                            break;
                        }
                    }
                    self.spatial.query(body.bounds(), &mut self.candidates);
                    for &other in &self.candidates {
                        if skip_collision(scene, id, other) {
                            continue;
                        }
                        if BoxShape::from_scene(scene, other)
                            .and_then(|obstacle| shapes::penetration(body, obstacle))
                            .is_some_and(|shift| shift.length_squared() > 1e-10)
                        {
                            return Err(
                                "Initial overlap cannot be resolved within four translation passes"
                                    .into(),
                            );
                        }
                    }
                    let mut remaining = velocity * dt;
                    delta = Vec3::ZERO;
                    for _ in 0..4 {
                        let start = body.bounds();
                        let end = body.translated(remaining).bounds();
                        self.spatial.query(
                            Aabb {
                                min: start.min.min(end.min),
                                max: start.max.max(end.max),
                            },
                            &mut self.candidates,
                        );
                        let mut hit: Option<(f32, Vec3)> = None;
                        for &other in &self.candidates {
                            if skip_collision(scene, id, other) {
                                continue;
                            }
                            let candidate = BoxShape::from_scene(scene, other)
                                .and_then(|obstacle| shapes::sweep(body, obstacle, remaining));
                            if let Some(candidate) = candidate {
                                if hit.is_none_or(|previous| candidate.0 < previous.0) {
                                    hit = Some(candidate);
                                }
                            }
                        }
                        let Some((time, normal)) = hit else {
                            delta += remaining;
                            break;
                        };
                        let traveled = remaining * time;
                        delta += traveled;
                        body = body.translated(traveled);
                        remaining *= 1.0 - time;
                        remaining -= normal * remaining.dot(normal).min(0.0);
                        velocity -= normal * velocity.dot(normal).min(0.0);
                        if remaining.length_squared() < 1e-12 {
                            break;
                        }
                    }
                }
            }
            delta += correction;
            let parent = scene.get(id).and_then(|node| node.parent);
            let local_delta = if let Some(parent) = parent {
                let matrix = scene.world_matrix(parent);
                if matrix.determinant().abs() < 1e-8 {
                    return Err("physics parent transform is singular".into());
                }
                matrix.inverse().transform_vector3(delta)
            } else {
                delta
            };
            if !local_delta.is_finite() {
                return Err("physics parent conversion is non-finite".into());
            }
            let node = scene.get_mut(id).ok_or("physics body disappeared")?;
            if !(node.position + local_delta).is_finite() {
                return Err("Physics position overflow".into());
            }
            node.position += local_delta;
            node.rigid_body.velocity = velocity;
            if scene.get(id).is_some_and(|node| !node.children.is_empty()) {
                // Parent movement affects every descendant collider, including statics.
                self.spatial.rebuild(scene, &self.colliders);
            } else if let Some(shape) = BoxShape::from_scene(scene, id) {
                self.spatial.update_shape(id, shape);
            }
        }
        if advanced {
            self.joints.solve(scene, dt)?;
            self.constraints.solve(scene, dt)?;
            self.joints.breaks.append(&mut self.constraints.breaks);
        } else {
            self.joints.breaks.clear();
            self.constraints.clear_breaks();
        }
        self.spatial.rebuild(scene, &self.colliders);
        self.update_character_bounds(scene, gravity, advanced);
        let result = self.contacts.update(scene, &self.active, &self.spatial);
        if result.is_err() {
            self.contacts.events.clear();
        }
        result
    }
    pub fn events(&self) -> &[raf_script::physics_api::PhysicsEvent] {
        &self.contacts.events
    }
    pub fn joint_breaks(&self) -> &[JointBreak] {
        &self.joints.breaks
    }

    /// Step one authored vehicle. Call once per fixed tick for every vehicle.
    ///
    /// This is the narrow runtime hook that does not require a `SceneNode`
    /// vehicle component yet. Suspension and tire impulses are applied directly
    /// to the body and are integrated by the next [`Self::step`] call.
    pub fn step_vehicle(
        &mut self,
        scene: &mut SceneGraph,
        body: SceneNodeId,
        config: &VehicleConfig,
        controls: VehicleControls,
        dt: f32,
        gravity: Vec3,
    ) -> Result<VehicleStepReport, String> {
        self.step_vehicle_with_terrain(scene, body, config, controls, dt, gravity, None)
    }

    /// Steps one authored vehicle against AABB colliders and an optional
    /// runtime terrain surface.
    ///
    /// Terrain suspension queries are scoped to this one call/tick and are
    /// bounded per wheel and per tick. A terrain miss keeps the AABB fallback.
    pub fn step_vehicle_with_terrain(
        &mut self,
        scene: &mut SceneGraph,
        body: SceneNodeId,
        config: &VehicleConfig,
        controls: VehicleControls,
        dt: f32,
        gravity: Vec3,
        terrain: Option<&dyn VehicleTerrainQuery>,
    ) -> Result<VehicleStepReport, String> {
        if !dt.is_finite() || dt <= 0.0 || !gravity.is_finite() {
            return Err("Vehicle timestep and gravity must be finite".into());
        }
        let _ = self.refresh(scene);
        self.spatial.rebuild(scene, &self.colliders);
        self.constraints.step_vehicle(
            scene,
            body,
            config,
            &self.spatial,
            controls,
            dt,
            gravity,
            terrain,
            true,
        )
    }

    /// Refreshes body/spatial state once before a host loops over every
    /// authored vehicle for the current fixed tick.
    pub fn begin_vehicle_tick(
        &mut self,
        scene: &SceneGraph,
        dt: f32,
        gravity: Vec3,
    ) -> Result<(), String> {
        if !dt.is_finite() || dt <= 0.0 || !gravity.is_finite() {
            return Err("Vehicle timestep and gravity must be finite".into());
        }
        let _ = self.refresh(scene);
        self.spatial.rebuild(scene, &self.colliders);
        self.constraints.begin_vehicle_tick();
        Ok(())
    }

    /// Steps one scene-authored vehicle without cloning its configuration.
    ///
    /// The component is temporarily moved out of the node so the solver can
    /// borrow it while mutating body velocities; it is always restored before
    /// returning. Call [`Self::begin_vehicle_tick`] once per tick first.
    pub fn step_authored_vehicle(
        &mut self,
        scene: &mut SceneGraph,
        body: SceneNodeId,
        controls: VehicleControls,
        dt: f32,
        gravity: Vec3,
    ) -> Result<VehicleStepReport, String> {
        self.step_authored_vehicle_with_terrain(scene, body, controls, dt, gravity, None)
    }

    /// Steps one scene-authored vehicle against AABB colliders and an optional
    /// runtime terrain surface. Call `begin_vehicle_tick` once per fixed tick
    /// first; terrain samples are cached only until that tick is reset.
    pub fn step_authored_vehicle_with_terrain(
        &mut self,
        scene: &mut SceneGraph,
        body: SceneNodeId,
        controls: VehicleControls,
        dt: f32,
        gravity: Vec3,
        terrain: Option<&dyn VehicleTerrainQuery>,
    ) -> Result<VehicleStepReport, String> {
        let config = scene
            .get_mut(body)
            .and_then(|node| node.vehicle.take())
            .ok_or("Vehicle component is missing")?;
        let result = self.constraints.step_vehicle(
            scene,
            body,
            &config,
            &self.spatial,
            controls,
            dt,
            gravity,
            terrain,
            false,
        );
        if let Some(node) = scene.get_mut(body) {
            node.vehicle = Some(config);
        }
        result
    }

    /// Retained vehicle state keyed by the body UUID. Intended for HUD/editor
    /// telemetry; the data is not serialized by the scene graph yet.
    pub fn vehicle_state(&self, body: uuid::Uuid) -> Option<&VehicleState> {
        self.constraints.vehicle_state(body)
    }

    /// Clears retained vehicle state. The next step starts from gear 0 and
    /// zero steering/suspension history.
    pub fn reset_vehicle(&mut self, body: uuid::Uuid) -> bool {
        self.constraints.reset_vehicle(body)
    }

    pub fn impacts(&self) -> &[PhysicsImpact] {
        &self.impacts
    }
    pub(crate) fn blocked(
        &mut self,
        s: &SceneGraph,
        actor: SceneNodeId,
        target: SceneNodeId,
        pos: Vec3,
        delta: Vec3,
    ) -> bool {
        self.spatial.query(
            Aabb {
                min: pos.min(pos + delta),
                max: pos.max(pos + delta),
            },
            &mut self.candidates,
        );
        let probe = BoxShape {
            center: pos,
            edges: [Vec3::X * 0.005, Vec3::Y * 0.005, Vec3::Z * 0.005],
        };
        self.candidates.iter().copied().any(|id| {
            id != actor
                && id != target
                && s.get(id).is_some_and(|n| !n.rigid_body.is_trigger)
                && self
                    .spatial
                    .shape(id)
                    .and_then(|shape| shapes::sweep(probe, shape, delta))
                    .is_some_and(|(t, _)| t < 1.)
        })
    }
    pub(crate) fn nearby(&self, a: Aabb, ids: &mut Vec<SceneNodeId>) {
        self.spatial.query(a, ids)
    }
    pub fn spatial_metrics(&self) -> SpatialMetrics {
        self.spatial.metrics()
    }
    fn update_character_bounds(&mut self, scene: &SceneGraph, gravity: Vec3, advanced: bool) {
        for &id in &self.dynamic {
            let Some(node) = scene.get(id) else {
                continue;
            };
            let Some(controller) = &node.character_controller else {
                continue;
            };
            let up = crate::physics_character::character_up(
                gravity,
                advanced && node.rigid_body.use_gravity && node.rigid_body.gravity_scale < 0.0,
            );
            let center = scene.world_matrix(id).transform_point3(Vec3::ZERO);
            let bounds = crate::physics_character::capsule_bounds(
                center,
                up,
                controller.radius,
                controller.height,
            );
            self.spatial.update_shape(id, bounds);
        }
    }
}
/// Maps the generic project input snapshot into vehicle controls.
///
/// The runtime never guesses keys. Binding an action or axis in the project
/// input settings is the only way to drive a vehicle:
/// - `wheeled.throttle` (axis or action, 0..1)
/// - `wheeled.steer` (axis -1..1) or `wheeled.steer_left` / `wheeled.steer_right`
/// - `wheeled.brake` (axis or action, 0..1)
/// - `wheeled.handbrake` (axis or action, 0..1)
///
/// Analog axes win over their digital action for the same control. Absent
/// bindings always produce zero.
pub fn vehicle_controls_from_input(input: &raf_script::InputSnapshot) -> VehicleControls {
    fn axis(input: &raf_script::InputSnapshot, name: &str) -> Option<f32> {
        input
            .axes
            .get(name)
            .copied()
            .filter(|value| value.is_finite())
    }
    fn action(input: &raf_script::InputSnapshot, name: &str) -> bool {
        input.keys_held.iter().any(|key| {
            key.get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("action:"))
                && key
                    .get(7..)
                    .is_some_and(|bound| bound.eq_ignore_ascii_case(name))
        })
    }
    fn digital(input: &raf_script::InputSnapshot, name: &str) -> f32 {
        if action(input, name) {
            1.0
        } else {
            0.0
        }
    }

    let throttle = axis(input, VehicleControls::THROTTLE_AXIS)
        .unwrap_or_else(|| digital(input, VehicleControls::THROTTLE_ACTION));
    let brake = axis(input, VehicleControls::BRAKE_AXIS)
        .unwrap_or_else(|| digital(input, VehicleControls::BRAKE_ACTION));
    let handbrake = axis(input, "wheeled.handbrake")
        .unwrap_or_else(|| digital(input, VehicleControls::HANDBRAKE_ACTION));
    let steer = axis(input, VehicleControls::STEER_AXIS).unwrap_or_else(|| {
        digital(input, VehicleControls::STEER_RIGHT_ACTION)
            - digital(input, VehicleControls::STEER_LEFT_ACTION)
    });
    VehicleControls {
        throttle,
        brake,
        handbrake,
        steer,
    }
    .sanitized()
}

fn skip_collision(scene: &SceneGraph, id: SceneNodeId, other: SceneNodeId) -> bool {
    id == other
        || is_trigger(scene, other)
        || !scene
            .get(id)
            .zip(scene.get(other))
            .is_some_and(|(a, b)| a.collider.interacts_with(&b.collider))
}
fn is_trigger(scene: &SceneGraph, id: SceneNodeId) -> bool {
    scene
        .get(id)
        .is_some_and(|node| node.rigid_body.enabled && node.rigid_body.is_trigger)
}
pub(super) fn world_bounds(scene: &SceneGraph, id: SceneNodeId) -> Option<Aabb> {
    raf_script::query_api::world_aabb(scene, id)
}
